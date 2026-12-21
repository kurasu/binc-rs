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
    run(&["copy", example.to_str().unwrap(), &url]).unwrap();
    run(&["copy", &url, "copy.binc"]).unwrap();
    let tree = run(&["tree", example.to_str().unwrap()]).unwrap();
    // The copies also have an id
    assert_eq!(
        tree.lines().count(),
        run(&["tree", &url]).unwrap().lines().count()
    );
    assert_ne!(run(&["tree", &url]), run(&["tree", "copy.binc"]));
    assert_eq!(run(&["list", &top]).unwrap(), "a/\n");
    assert_eq!(run(&["list", "."]).unwrap(), "copy.binc\nserver/\n");
    assert_eq!(
        run(&["history", &url, "--last", "1"])
            .unwrap()
            .lines()
            .count(),
        1
    );
    run(&["validate", "copy.binc"]).unwrap();

    run(&["create", "new.binc"]).unwrap();
    for (from, to) in [("copy.binc", "new.binc"), ("copy.binc", &url)] {
        let error = run(&["copy", from, to]).unwrap_err();
        assert!(error.contains("already"), "{error}");
    }
    run(&["create", &format!("{top}/new.binc")]).unwrap();
    assert!(run(&["tree", &format!("{top}/nothing.binc")]).is_err());
    drop(server);
    assert!(run(&["tree", &url]).is_err());
    std::fs::remove_dir_all(&folder).unwrap();
}
