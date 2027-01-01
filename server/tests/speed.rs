//! Prints how long things take with a large document. Run it with
//! `cargo test --release -p binc-server --test speed -- --ignored --nocapture`

use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc_repo::{DocHandle, RIGHTS, Repo, Right, Rights, Who};
use std::time::{Duration, Instant};

#[test]
#[ignore = "only prints measurements"]
fn large_document() {
    const NODES: usize = 100_000;
    const LIMIT: Duration = Duration::from_secs(60);
    let folder = std::env::temp_dir().join(format!("binc-speed-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let config = binc_server::Config::new(&folder, ([127, 0, 0, 1], 0).into());
    let server = binc_server::start(config).unwrap();
    let url = format!("binc://{}/a.binc", server.address);

    let new = Repo::new().create();
    for _ in 0..NODES / 10 {
        new.transact(|tx| {
            let parent = tx.add_node("list", NodeId::ROOT_NODE)?;
            for _ in 0..9 {
                let node = tx.add_node("item", parent)?;
                tx.set_string(node, "text", "some text of a usual size")?;
            }
            Ok(())
        })
        .unwrap();
    }
    let time = |what: &str, f: &dyn Fn()| {
        let start = Instant::now();
        f();
        println!("{what}: {:?}", start.elapsed());
    };
    time("upload", &|| new.upload(&url).unwrap());
    let size = std::fs::metadata(folder.join("a.binc")).unwrap().len();
    println!("{NODES} nodes, {size} bytes");
    let doc = Repo::new().open(&url).unwrap();
    time("first open", &|| doc.wait(LIMIT).unwrap());
    let other = Repo::new().open(&url).unwrap();
    time("second open", &|| other.wait(LIMIT).unwrap());

    let mut times = vec![];
    let events = other.subscribe();
    for i in 0..200 {
        let start = Instant::now();
        let name = i.to_string();
        doc.transact(|tx| tx.set_name(NodeId::new(1), &name))
            .unwrap();
        while other.view().get(NodeId::new(1)).unwrap().get_name() != Some(&name) {
            events.recv_timeout(LIMIT).unwrap();
        }
        times.push(start.elapsed());
        doc.wait(LIMIT).unwrap();
    }
    times.sort();
    println!(
        "until others see an edit: median {:?}, longest {:?}",
        times[100], times[199]
    );
    drop((doc, other, server));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// How much a server can do for several people, who each edit a document of their own
#[test]
#[ignore = "only prints measurements"]
fn throughput() {
    const LIMIT: Duration = Duration::from_secs(60);
    const MEGABYTES: usize = 100;
    let folder = std::env::temp_dir().join(format!("binc-throughput-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut config = binc_server::Config::new(&folder, ([127, 0, 0, 1], 0).into());
    config.max_message = 256 << 20;
    let server = binc_server::start(config).unwrap();
    let url = |name: &str| format!("binc://{}/{name}.binc", server.address);

    // Bytes that can't be compressed
    let mut state = 1u64;
    let mut file = || {
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 32) as u8
        };
        AttributeValue::from((0..1_000_000).map(|_| next()).collect::<Vec<u8>>())
    };
    let large = Repo::new().create();
    for _ in 0..MEGABYTES {
        let content = file();
        large
            .transact(|tx| {
                let node = tx.add_node("file", NodeId::ROOT_NODE)?;
                tx.set_attribute(node, "content", content)
            })
            .unwrap();
    }
    let speed = |what: &str, start: Instant| {
        let time = start.elapsed();
        println!("{what}: {:.0} MB/s", MEGABYTES as f64 / time.as_secs_f64());
    };
    let start = Instant::now();
    large.upload(&url("large")).unwrap();
    speed("upload", start);
    for what in ["open for the first time", "open while it is in use"] {
        let start = Instant::now();
        let doc = Repo::new().open(url("large")).unwrap();
        doc.wait(LIMIT).unwrap();
        speed(what, start);
        std::mem::forget(doc);
    }

    for people in [1, 4, 16, 64] {
        let documents: Vec<DocHandle> = (0..people)
            .map(|i| {
                let url = url(&format!("small-{people}-{i}"));
                let new = Repo::new().create();
                new.upload(&url).unwrap();
                let doc = Repo::new().open(&url).unwrap();
                doc.wait(LIMIT).unwrap();
                doc
            })
            .collect();
        let start = Instant::now();
        let count: usize = std::thread::scope(|scope| {
            let edit = |doc: DocHandle| {
                let mut count = 0;
                while start.elapsed() < Duration::from_secs(2) {
                    let name = count.to_string();
                    doc.transact(|tx| tx.set_name(NodeId::ROOT_NODE, &name))
                        .unwrap();
                    doc.wait(LIMIT).unwrap();
                    count += 1;
                }
                count
            };
            let threads = documents.into_iter().map(|d| scope.spawn(move || edit(d)));
            let threads: Vec<_> = threads.collect();
            threads.into_iter().map(|t| t.join().unwrap()).sum()
        });
        let rate = count as f64 / start.elapsed().as_secs_f64();
        println!("{people} people, who wait for each change to be stored: {rate:.0} changes/s");
    }
    drop(server);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// How much it costs that many follow the same folder (SP26). It needs many open files: `ulimit -n 20000`.
#[test]
#[ignore = "only prints measurements"]
fn followers() {
    follow(false);
}

/// The same when each of the 100 folders has its own rights (SP27)
#[test]
#[ignore = "only prints measurements"]
fn followers_with_rights() {
    follow(true);
}

fn follow(with_rights: bool) {
    const LIMIT: Duration = Duration::from_secs(60);
    const DOCUMENTS: usize = 10_000;
    const FOLLOWERS: usize = 1000;
    let name = format!("binc-followers-{with_rights}-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    let new = Repo::new().create();
    new.transact(|tx| tx.set_name(NodeId::ROOT_NODE, "new"))
        .unwrap();
    let path = std::env::temp_dir().join(format!("binc-followers-{}.binc", std::process::id()));
    new.save_as(&path).unwrap();
    drop(new);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    for i in 0..DOCUMENTS {
        let folder = folder.join(format!("{}", i % 100));
        std::fs::create_dir_all(&folder).unwrap();
        // Not with `save_as`, which waits for the disk each time
        std::fs::write(folder.join(format!("{i}.binc")), &bytes).unwrap();
    }
    if with_rights {
        let group = Who::Group("group".to_string());
        let rights = Rights(vec![(Who::Everybody, Right::Write), (group, Right::Manage)]);
        let new = Repo::new().create();
        new.transact(|tx| rights.write(tx)).unwrap();
        for i in 0..100 {
            new.save_as(folder.join(i.to_string()).join(RIGHTS))
                .unwrap();
        }
    }
    let mut config = binc_server::Config::new(&folder, ([127, 0, 0, 1], 0).into());
    config.max_connections = 2 * FOLLOWERS;
    let server = binc_server::start(config).unwrap();
    let url = |i: usize| format!("binc://{}/{}/{i}.binc", server.address, i % 100);

    let repo = Repo::new();
    let documents: Vec<DocHandle> = (0..50).map(|i| repo.open(url(i)).unwrap()).collect();
    documents.iter().for_each(|d| d.wait(LIMIT).unwrap());
    let edit = |doc: &DocHandle, i: usize| {
        let start = Instant::now();
        doc.transact(|tx| tx.set_name(NodeId::ROOT_NODE, &i.to_string()))
            .unwrap();
        doc.wait(LIMIT).unwrap();
        start.elapsed()
    };
    let edits = |what: &str| {
        let mut times = vec![];
        for i in 0..1000 {
            times.push(edit(&documents[i % documents.len()], i));
            std::thread::sleep(Duration::from_millis(4));
        }
        times.sort();
        println!(
            "{what}, until a change is stored: median {:?}, 99 %: {:?}, longest {:?}",
            times[500], times[990], times[999]
        );
    };
    edits("without followers");

    let start = Instant::now();
    let top = format!("binc://{}", server.address);
    let follow = |_| repo.follow(&top, true, binc_repo::Details::LAST_CHANGE);
    let followers: Vec<_> = (0..FOLLOWERS).map(|i| follow(i).unwrap()).collect();
    let wait_for = |is_done: &(dyn Fn(&binc_repo::Entries) -> bool + Sync)| {
        for follower in &followers {
            while !follower.entries().is_some_and(|e| is_done(&e)) {
                assert!(start.elapsed() < 2 * LIMIT, "{:?}", follower.status());
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    };
    wait_for(&|entries| entries.len() == DOCUMENTS + 100);
    println!("{FOLLOWERS} first lists: {:?}", start.elapsed());

    let revision = |entries: &binc_repo::Entries| {
        let change = entries["0/0.binc"].last_change.as_ref();
        change.map_or(0, |c| c.revision)
    };
    std::thread::sleep(Duration::from_secs(2));
    let before = revision(&followers[0].entries().unwrap());
    let changed = Instant::now();
    edit(&documents[0], 1_000_000);
    println!("one change is stored after {:?}", changed.elapsed());
    wait_for(&|entries| revision(entries) != before);
    println!("everybody has heard of it after {:?}", changed.elapsed());
    edits("with followers");
    drop((documents, followers, server));
    std::fs::remove_dir_all(&folder).unwrap();
}
