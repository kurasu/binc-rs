//! Prints how long things take with a large document. Run it with
//! `cargo test --release -p binc-server --test speed -- --ignored --nocapture`

use binc::node_id::NodeId;
use binc_repo::Repo;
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
