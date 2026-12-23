use std::path::Path;
use std::process::Command;

/// Returns what the program prints, or the error
fn binc(folder: &Path, arguments: &[&str]) -> Result<String, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_binc"));
    command.args(arguments).env("BINC_TOKEN", "secret");
    let output = command.current_dir(folder).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    match output.status.success() {
        true => Ok(text(output.stdout)),
        false => Err(text(output.stderr)),
    }
}

#[test]
fn files_and_servers() {
    let folder = std::env::temp_dir().join(format!("binc-cli-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("server")).unwrap();
    let address = ([127, 0, 0, 1], 0).into();
    let mut config = binc_server::Config::new(folder.join("server"), address);
    config.token = "secret".to_string();
    let server = binc_server::start(config).unwrap();
    let top = format!("binc://{}", server.address);
    let url = format!("{top}/a/b.binc");

    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../conformance/vectors/v1");
    let entry = std::fs::read_dir(example).unwrap().next().unwrap().unwrap();
    let example = entry.path().with_extension("binc");
    let run = |arguments: &[&str]| binc(&folder, arguments);
    run(&["cp", example.to_str().unwrap(), &url]).unwrap();
    run(&["cp", &url, "copy.binc"]).unwrap();
    let tree = run(&["tree", example.to_str().unwrap()]).unwrap();
    // The copies also have an id
    assert_eq!(
        tree.lines().count(),
        run(&["tree", &url]).unwrap().lines().count()
    );
    assert_ne!(run(&["tree", &url]), run(&["tree", "copy.binc"]));
    assert_eq!(run(&["ls", &top]).unwrap(), "a/\n");
    assert_eq!(run(&["ls", "."]).unwrap(), "copy.binc\nserver/\n");
    let last = run(&["log", &url, "-n", "1"]).unwrap();
    assert_eq!(last.lines().count(), 1);
    run(&["check", "copy.binc"]).unwrap();

    // Without a terminal, the full-screen program isn't started
    assert!(run(&[]).unwrap_err().contains("needs a terminal"));
    assert!(run(&[&top]).unwrap_err().contains("needs a terminal"));

    // Text from a document can't control the terminal
    let doc = binc_repo::Repo::new().create();
    let evil = "\x1b]0;title\x07\x1b[31m\nname";
    doc.transact(|tx| {
        let root = binc::node_id::NodeId::ROOT_NODE;
        let node = tx.add_node(evil, root)?;
        tx.set_name(node, evil)?;
        tx.set_string(node, evil, evil)?;
        tx.set_string(root, "binc.type", evil)
    })
    .unwrap();
    doc.save_as(folder.join("server/evil.binc")).unwrap();
    let on_server = format!("{top}/evil.binc");
    for arguments in [
        &["tree", "server/evil.binc"][..],
        &["tree", &on_server],
        &["cat", "server/evil.binc#1"],
        &["diff", &on_server],
        &["ls", "-l", &top],
        &["log", &on_server, "--edits"],
        &["check", "server/evil.binc"],
    ] {
        let text = run(arguments).unwrap();
        assert!(text.contains("\\u{1b}[31m\\nname"), "{text}");
        let is_safe = |c: char| c == '\n' || !c.is_control();
        assert!(text.chars().all(is_safe), "{text:?}");
    }
    std::fs::remove_file(folder.join("server/evil.binc")).unwrap();

    run(&["new", "new.binc"]).unwrap();
    for (from, to) in [("copy.binc", "new.binc"), ("copy.binc", &url)] {
        let error = run(&["cp", from, to]).unwrap_err();
        assert!(error.contains("already"), "{error}");
    }
    run(&["new", &format!("{top}/new.binc")]).unwrap();
    assert!(run(&["tree", &format!("{top}/nothing.binc")]).is_err());
    drop(server);
    assert!(run(&["tree", &url]).is_err());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn compact() {
    use std::io::Write;
    use std::process::Stdio;

    let folder = std::env::temp_dir().join(format!("binc-cli-compact-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("a.binc");
    let doc = binc_repo::Repo::new().create();
    for (name, time) in [("a", 1000), ("b", 2000)] {
        let root = binc::node_id::NodeId::ROOT_NODE;
        doc.transact(|tx| tx.set_name(root, name)).unwrap();
        let message = name.to_string();
        let info = binc::operation::TransactionInfo {
            message,
            time,
            ..Default::default()
        };
        doc.add_snapshot(info).unwrap();
    }
    doc.save_as(&path).unwrap();
    drop(doc);
    let old = std::fs::read(&path).unwrap();
    let run = |arguments: &[&str]| binc(&folder, arguments);

    // Without an answer, or with another one
    for answer in ["", "n\n"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_binc"));
        let command = command.args(["compact", "a.binc", "--keep", "1y"]);
        let command = command.current_dir(&folder).stdin(Stdio::piped());
        let mut process = command.stdout(Stdio::null()).spawn().unwrap();
        // It may have ended already, because nothing is read
        let _ = process.stdin.take().unwrap().write_all(answer.as_bytes());
        assert_eq!(process.wait().unwrap().code(), Some(2));
        assert_eq!(std::fs::read(&path).unwrap(), old);
    }
    assert!(run(&["compact", "a.binc", "--yes"]).is_err());
    assert!(run(&["compact", "a.binc", "--keep", "1", "--yes"]).is_err());
    assert!(run(&["compact", "a.binc", "--keep-since", "c", "--yes"]).is_err());
    let error = run(&["compact", "binc://localhost/a", "--keep", "1y"]).unwrap_err();
    assert!(error.contains("only the server"), "{error}");

    let text = run(&["compact", "a.binc", "--keep-since", "a", "--yes"]).unwrap();
    assert!(text.contains("removes 2 of 4"), "{text}");
    let text = run(&["compact", "a.binc", "--keep", "1y", "--yes"]).unwrap();
    assert!(text.contains("removes 2 of 2"), "{text}");
    let text = run(&["compact", "a.binc", "--keep", "nothing", "--yes"]).unwrap();
    assert!(text.contains("nothing to remove"), "{text}");
    assert_eq!(run(&["tree", "a.binc"]).unwrap(), "b  #0\n");
    run(&["check", "a.binc"]).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn login() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let folder = std::env::temp_dir().join(format!("binc-cli-login-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("server")).unwrap();
    let local = ([127, 0, 0, 1], 0).into();
    let provider = fake_provider::Provider::start(local).unwrap();
    let mut config = binc_server::Config::new(folder.join("server"), local);
    config.login = Some(binc_server::LoginConfig {
        issuer: provider.issuer.clone(),
        client_id: fake_provider::CLIENT_ID.to_string(),
        audience: fake_provider::AUDIENCE.to_string(),
        groups: vec!["binc".to_string()],
        users: vec![],
        groups_claim: "groups".to_string(),
        scopes: "openid profile groups offline_access".to_string(),
    });
    let server = binc_server::start(config).unwrap();
    let url = format!("binc://{}/a.binc", server.address);
    let command = |arguments: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_binc"));
        command
            .args(arguments)
            .env_remove("BINC_TOKEN")
            // Never the password store of whoever runs the tests
            .env("BINC_LOGIN_DIR", folder.join("logins"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    };
    let run = |arguments: &[&str]| {
        let output = command(arguments).output().unwrap();
        let error = String::from_utf8(output.stderr).unwrap();
        (output.status.success(), error)
    };
    let (is_ok, error) = run(&["new", &url]);
    assert!(!is_ok && error.contains("binc login"), "{error}");

    // Nobody can say yes, so nothing starts
    let (is_ok, error) = run(&["login", "--device", &url]);
    assert!(!is_ok && error.contains("--yes"), "{error}");
    assert_eq!(
        command(&["ls", &url]).output().unwrap().status.code(),
        Some(5)
    );

    let mut process = command(&["login", "--device", "--yes", &url])
        .spawn()
        .unwrap();
    let mut output = String::new();
    for line in BufReader::new(process.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if let Some((_, page)) = line.split_once("already: ") {
            reqwest::blocking::get(format!("{page}&login=alice")).unwrap();
        }
        output += &line;
    }
    assert!(output.contains(&provider.issuer), "{output}");
    assert!(process.wait().unwrap().success());
    assert!(output.contains("Logged in as alice"), "{output}");

    assert_eq!(run(&["new", &url]), (true, String::new()));
    assert_eq!(run(&["tree", &url]), (true, String::new()));
    assert!(run(&["logout", &url]).0);
    assert!(!run(&["tree", &url]).0);
    drop(server);
    std::fs::remove_dir_all(&folder).unwrap();
}
