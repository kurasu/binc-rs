//! What a script does with the program: each step is a process of its own

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

struct Script {
    folder: PathBuf,
}

struct Ran {
    code: i32,
    output: Vec<u8>,
    error: String,
}

impl Ran {
    fn text(&self) -> &str {
        assert_eq!(self.code, 0, "{}", self.error);
        assert_eq!(self.error, "");
        std::str::from_utf8(&self.output).unwrap()
    }

    fn json(&self) -> Vec<Value> {
        let lines = self
            .text()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap());
        let lines: Vec<Value> = lines.collect();
        assert!(lines.iter().all(|l| l["version"] == 1), "{lines:?}");
        lines
    }

    /// The exit code and the kind of the error
    fn failed(&self) -> (i32, String) {
        let error: Value = serde_json::from_str(&self.error).unwrap_or_default();
        let output = String::from_utf8_lossy(&self.output);
        assert!(output.is_empty(), "{output}");
        (
            self.code,
            error["error"]["kind"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    }
}

impl Script {
    fn new(name: &str) -> Script {
        let folder =
            std::env::temp_dir().join(format!("binc-script-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("server")).unwrap();
        Script { folder }
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_binc"));
        command.args(arguments).current_dir(&self.folder);
        // Never those of whoever runs the tests
        command
            .env("HOME", &self.folder)
            .env("BINC_LOGIN_DIR", self.folder.join("logins"));
        command.env_remove("BINC_TOKEN");
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run_with(&self, arguments: &[&str], input: &str) -> Ran {
        let mut process = self
            .command(arguments)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
        let output = process.wait_with_output().unwrap();
        Ran {
            code: output.status.code().unwrap(),
            output: output.stdout,
            error: String::from_utf8(output.stderr).unwrap(),
        }
    }

    fn run(&self, arguments: &[&str]) -> Ran {
        self.run_with(arguments, "")
    }

    fn server(&self) -> (binc_server::Running, String) {
        let address = ([127, 0, 0, 1], 0).into();
        let mut config = binc_server::Config::new(self.folder.join("server"), address);
        config.tcp_address = Some(address);
        let server = binc_server::start(config).unwrap();
        let url = format!("binc://{}/recipes.binc", server.address);
        (server, url)
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Everything that a script does with one document, which works the same everywhere
fn make_edit_and_compare(s: &Script, doc: &str) {
    let at = |node: &str| format!("{doc}#{node}");
    let run = |arguments: &[&str]| s.run(arguments);
    assert_eq!(
        run(&["new", doc, "--type", "https://example.com/recipes"]).text(),
        ""
    );
    assert_eq!(run(&["add", doc, "--name", "Soups"]).text(), "#1\n");
    let added = run(&[
        "add",
        &at("/Soups"),
        "--name=Tomato",
        "--type=recipe",
        "--tag=cheap",
        "minutes:u8=25",
        "text=Fry it\nslowly",
        "-m",
        "The first one",
    ]);
    assert_eq!(added.text(), "#2\n");
    let added = run(&[
        "add",
        &at("/Soups"),
        "--name",
        "Leek",
        "minutes=40",
        "--first",
        "--json",
    ]);
    assert_eq!(added.json()[0]["nodes"], json!([{"id": 3}]));

    // Single values are for other programs
    assert_eq!(
        run(&["cat", &at("/Soups/Tomato"), "text"]).text(),
        "Fry it\nslowly\n"
    );
    let node = &run(&["cat", &at("2"), "--json"]).json()[0];
    assert_eq!(node["path"], "/Soups/Tomato");
    assert_eq!(node["tags"], json!(["cheap"]));
    // It got the type that the attribute has elsewhere
    let minutes = run(&["cat", &at("/Soups/Leek"), "minutes", "--json"]);
    assert_eq!(
        minutes.json()[0],
        json!({"version": 1, "type": "u8", "value": 40})
    );
    assert!(
        run(&["cat", &at("2")])
            .text()
            .contains("text     Fry it\n         slowly")
    );

    assert_eq!(run(&["snapshot", doc, "Draft"]).text(), "");
    assert_eq!(run(&["diff", doc]).text(), "");
    // Setting it to what it is changes nothing
    let count = run(&["log", doc]).text().lines().count();
    assert_eq!(run(&["set", &at("/Soups/Tomato"), "minutes=25"]).text(), "");
    let again = [
        "set",
        &at("2"),
        "--name=Tomato",
        "--type=recipe",
        "--tag=cheap",
    ];
    assert_eq!(run(&again).text(), "");
    assert_eq!(
        run(&["unset", &at("2"), "nothing", "--tag=none"]).text(),
        ""
    );
    assert_eq!(run(&["mv", &at("3"), "--first"]).text(), "");
    assert_eq!(run(&["mv", &at("2"), "/Soups"]).text(), "");
    assert_eq!(run(&["log", doc]).text().lines().count(), count);

    // Many edits are one transaction, or none
    let edits = r#"
        {"op": "add", "parent": "/", "name": "Bread", "as": "bread"}
        [{"op": "add", "parent": "$bread", "name": "Rye", "attributes": {"minutes": 90, "big": 1e300}},
         {"op": "set", "node": "/Soups/Tomato", "attributes": {"photo": {"type": "binary", "value": "AP8="}}}]
        {"op": "move", "node": "/Soups/Leek", "after": 2}
        {"op": "unset", "node": 2, "attributes": ["text"], "tags": ["cheap"]}
        {"op": "comment", "node": "$bread", "text": "Good?"}
    "#;
    let made = run_edit(s, doc, edits);
    let expected =
        json!({"version": 1, "nodes": [{"id": 4, "as": "bread"}, {"id": 5}], "comments": [1]});
    assert_eq!(made.json(), [expected]);
    assert_eq!(run(&["log", doc]).text().lines().count(), count + 1);
    let wrong = format!("{edits} {{\"op\": \"remove\", \"node\": \"/Nothing\"}}");
    assert_eq!(
        run_edit(s, doc, &wrong).failed(),
        (3, "not_found".to_string())
    );
    let error = run_edit(s, doc, &wrong).error;
    assert!(error.contains("edit 7"), "{error}");
    assert_eq!(run(&["log", doc]).text().lines().count(), count + 1);
    let photo = run(&["cat", &at("2"), "photo"]);
    assert_eq!((photo.code, photo.output), (0, vec![0, 255]));

    assert_eq!(
        run(&["comment", doc, "Very", "--answer", "1"]).text(),
        "2\n"
    );
    assert_eq!(run(&["comment", doc, "--resolve", "1"]).text(), "");
    let comments = run(&["comment", doc, "--json"]).json();
    let texts: Vec<_> = comments.iter().map(|c| &c["text"]).collect();
    assert_eq!(texts, ["Good?", "Very"]);
    assert_eq!(
        (&comments[0]["resolved"], &comments[1]["answers"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(comments[1]["node"], 4);

    // What has changed since the snapshot
    let changes = run(&["diff", doc, "--from", "Draft", "--json"]).json();
    let changes: Vec<_> = changes
        .iter()
        .map(|c| (c["change"].as_str().unwrap(), c["node"].as_u64().unwrap()))
        .collect();
    for change in [
        ("added", 4),
        ("added", 5),
        ("moved", 2),
        ("attribute", 2),
        ("tag", 2),
    ] {
        // Either of the two that changed places may be the one that moved
        let is_there =
            changes.contains(&change) || change.0 == "moved" && changes.contains(&("moved", 3));
        assert!(is_there, "{change:?} {changes:?}");
    }
    assert_eq!(run(&["diff", doc, "--from", "now"]).text(), "");
    let before = run(&["tree", &at("/Soups"), "--at", "Draft", "--json"]).json();
    let names: Vec<_> = before.iter().map(|n| n["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Soups", "Leek", "Tomato"]);
    let log = run(&["log", doc, "--json", "--edits"]).json();
    let first = log
        .iter()
        .find(|e| e["message"] == "The first one")
        .unwrap();
    assert!(first["time"].as_u64().unwrap() > 0 && first["author"] != "");
    assert_eq!(
        first["changes"][0],
        json!({"node": 2, "text": "Added “Tomato”"})
    );
    let snapshot = log.iter().find(|e| e["kind"] == "snapshot").unwrap();
    let revision = snapshot["revision"].to_string();
    assert_eq!(
        run(&["tree", doc, "--at", &revision]).text(),
        run(&["tree", doc, "--at", "Draft"]).text()
    );

    assert_eq!(
        run(&["mv", &at("/Soups/Leek"), "/Bread", "--before", "/Bread/Rye"]).text(),
        ""
    );
    assert_eq!(run(&["rm", &at("/Bread/Leek"), "/Soups/Tomato"]).text(), "");
    let names = run(&["tree", doc, "--json"]).json();
    let names: Vec<_> = names
        .iter()
        .map(|n| n["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names, ["", "Soups", "Bread", "Rye"]);
    let top = run(&["tree", doc, "--depth", "1"]);
    assert_eq!(top.text().lines().count(), 3);

    // Scripts can tell why something didn't work
    for (arguments, expected) in [
        (vec!["cat", &at("/Nothing")], (3, "not_found")),
        (vec!["cat", &at("99")], (3, "not_found")),
        (vec!["cat", doc, "nothing"], (3, "not_found")),
        (vec!["tree", doc, "--at", "Nothing"], (3, "not_found")),
        (vec!["tree", doc, "--at", "99999"], (3, "not_found")),
        (vec!["comment", doc, "--resolve", "9"], (3, "not_found")),
        (vec!["cat", &at("Soups")], (2, "usage")),
        (vec!["rm", doc], (2, "usage")),
        (vec!["rm", &at("0")], (6, "refused")),
        (vec!["mv", &at("4"), "5"], (6, "refused")),
        (vec!["mv", &at("4")], (2, "usage")),
        (vec!["mv", &at("4"), "--after", "4"], (2, "usage")),
        (vec!["set", &at("4"), "minutes=many"], (2, "usage")),
        (vec!["set", &at("4"), "minutes"], (2, "usage")),
        (vec!["log", &at("4")], (2, "usage")),
        (vec!["nonsense"], (2, "usage")),
    ] {
        let ran = run(&[&arguments[..], &["--json"]].concat());
        assert_eq!(
            ran.failed(),
            (expected.0, expected.1.to_string()),
            "{arguments:?}"
        );
    }
    assert_eq!(run(&["add", doc, "--name", "Bread"]).text(), "#6\n");
    assert_eq!(
        run(&["cat", &at("/Bread"), "--json"]).failed(),
        (3, "ambiguous".to_string())
    );
    // Only one of them has it
    assert!(run(&["cat", &at("/Bread/Rye")]).text().contains("#5"));
}

fn run_edit(s: &Script, doc: &str, edits: &str) -> Ran {
    s.run_with(&["edit", doc, "-m", "Many", "--json"], edits)
}

#[test]
fn a_script_with_a_file() {
    let s = Script::new("file");
    make_edit_and_compare(&s, "a.binc");
    assert!(s.run(&["check", "a.binc"]).text().contains("No problems"));
    let list = &s.run(&["ls", "-l", "--json"]).json()[0];
    assert_eq!(
        (&list["name"], &list["type"]),
        (&json!("a.binc"), &json!("https://example.com/recipes"))
    );

    // Several at the same time wait for each other
    let add = |i: usize| {
        s.command(&["add", "a.binc#/Soups", &format!("i={i}")])
            .spawn()
            .unwrap()
    };
    let processes: Vec<_> = (0..8).map(add).collect();
    for process in processes {
        let output = process.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{:?}",
            String::from_utf8(output.stderr)
        );
    }
    assert_eq!(s.run(&["tree", "a.binc#/Soups"]).text().lines().count(), 9);

    // But not for ever
    let doc = binc_repo::Repo::new()
        .open(s.folder.join("a.binc"))
        .unwrap();
    let ran = s.run(&["set", "a.binc", "a=1", "--json"]);
    assert_eq!(ran.failed(), (1, "in_use".to_string()));
    assert_eq!(s.run(&["tree", "a.binc", "--depth", "0"]).code, 0);
    drop(doc);

    // A damaged file is shown as far as possible, and not changed
    let path = s.folder.join("a.binc");
    let mut bytes = std::fs::read(&path).unwrap();
    // It can start anywhere, because the name of the user is in the file
    let middle = bytes.len() / 2;
    bytes[middle..].fill(0xFF);
    std::fs::write(&path, &bytes).unwrap();
    let ran = s.run(&["set", "a.binc", "a=1", "--json"]);
    assert_eq!(ran.failed(), (7, "damaged".to_string()));
    assert_eq!(s.run(&["check", "a.binc"]).code, 7);
    let shown = s.run(&["tree", "a.binc"]);
    assert!(
        shown.code == 0 && shown.error.contains("Warning"),
        "{}",
        shown.error
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // The rest can be saved to another file
    let ran = s.run(&["repair", "a.binc", "repaired.binc"]);
    let text = ran.text();
    assert!(
        text.contains("Left out everything") || text.contains("incomplete change"),
        "{text}"
    );
    s.run(&["add", "repaired.binc", "--name=New"]).text();
    std::fs::write(&path, "text").unwrap();
    assert_eq!(
        s.run(&["tree", "a.binc", "--json"]).failed(),
        (7, "damaged".to_string())
    );
    let ran = s.run(&["tree", "missing.binc", "--json"]);
    assert_eq!(ran.failed(), (3, "not_found".to_string()));
}

#[test]
fn a_script_with_a_server() {
    let s = Script::new("server");
    let (server, url) = s.server();
    make_edit_and_compare(&s, &url);
    let folder = format!("binc://{}/", server.address);
    let list = &s.run(&["ls", "--long", &folder, "--json"]).json()[0];
    assert_eq!(list["name"], "recipes.binc");
    let missing = s.run(&["tree", &format!("{folder}missing"), "--json"]);
    assert_eq!(missing.failed(), (3, "not_found".to_string()));
    let missing = s.run(&["ls", &format!("{folder}missing/"), "--json"]);
    assert_eq!(missing.failed(), (3, "not_found".to_string()));

    // Copies in both directions, into a folder
    std::fs::create_dir(s.folder.join("copies")).unwrap();
    s.run(&["cp", &url, "copies"]).text();
    std::fs::rename(
        s.folder.join("copies/recipes.binc"),
        s.folder.join("copies/a b.binc"),
    )
    .unwrap();
    s.run(&["cp", "copies/a b.binc", &folder]).text();
    let copy = format!("{folder}a%20b.binc");
    let names = |doc: &str| s.run(&["tree", doc, "--json"]).json().len();
    assert_eq!(names(&copy), names(&url));
    // The same one again is no problem, because the answer may have been lost. Another one is.
    s.run(&["cp", "copies/a b.binc", &folder]).text();
    s.run(&["new", "other.binc"]).text();
    let other = s.run(&["cp", "other.binc", &copy, "--json"]);
    assert_eq!(other.failed(), (6, "refused".to_string()));
    s.run(&["cp", &copy, "."]).text();
    assert!(s.folder.join("a b.binc").exists());

    // Both have the same nodes, and only the id of the document is different
    let changes = s.run(&["diff", &url, "a b.binc", "--json"]).json();
    assert!(
        changes.len() == 1 && changes[0]["attribute"] == "binc.id",
        "{changes:?}"
    );

    drop(server);
    for arguments in [["tree", &url], ["rm", &format!("{url}#1")], ["ls", &folder]] {
        let ran = s.run(&[&arguments[..], &["--json"]].concat());
        assert_eq!(
            ran.failed(),
            (4, "no_connection".to_string()),
            "{arguments:?}"
        );
    }
}

#[test]
fn moving_and_deleting() {
    let s = Script::new("moving");
    let (_server, url) = s.server();
    let url = url.replace("/recipes.binc", "");
    let at = |path: &str| format!("{url}/{path}");
    let line = |ran: Ran| ran.text().trim_end().to_string();
    s.run(&["new", &at("team/plan.binc")]).text();
    s.run(&["new", &at("team/people.binc")]).text();
    s.run(&["add", &at("team/people.binc"), "--name", "Walter Sobchak"])
        .text();
    let sources = ["source", &at("team/plan.binc"), &at("team/people.binc")];
    s.run(&sources).text();

    // The sources of the document are still found
    let new = line(s.run(&["rename", &at("team/plan.binc"), "/old/"]));
    assert_eq!(new, at("old/plan.binc"));
    let source = &s.run(&["source", &new, "--json"]).json()[0];
    assert_eq!(source["address"], "../team/people.binc");
    // And the document by its old address
    let named = "who:reference=people#/Walter Sobchak";
    s.run(&["set", &at("team/plan.binc"), named]).text();
    let ran = s.run(&["move", &at("team/plan.binc"), "x.binc"]);
    assert!(ran.error.contains("old/plan.binc"), "{}", ran.error);
    assert_eq!(ran.failed().0, 3);

    let ran = s.run(&["rename", &at("old/plan.binc"), "/team/people.binc"]);
    assert_eq!(ran.failed().0, 6);
    assert_eq!(s.run(&["rename", "a.binc", "b.binc"]).failed().0, 2);
    assert_eq!(s.run(&["delete", &at("nothing")]).failed().0, 3);
    assert_eq!(s.run(&["delete", &url]).failed().0, 2);

    s.run(&["delete", &at("team"), &at("old/plan.binc")]);
    // The folder of a single document stays
    assert_eq!(s.run(&["ls", &url]).text(), "old/\n");
    let trash = s.run(&["trash", &url, "--json"]).json();
    let mut old: Vec<_> = trash.iter().map(|t| t["old_address"].clone()).collect();
    old.sort_by_key(ToString::to_string);
    assert_eq!(old, [at("old/plan.binc"), at("team/people.binc")]);
    assert!(s.run(&["trash", &url]).text().contains("old/plan.binc"));
    let there = trash[0]["address"].as_str().unwrap();
    s.run(&["add", there, "--name", "in the trash"]).text();

    let restored = line(s.run(&["restore", &at("old/plan.binc")]));
    assert_eq!(restored, at("old/plan.binc"));
    let restored = line(s.run(&["restore", &at("team"), "/group"]));
    assert_eq!(restored, at("group"));
    s.run(&["tree", &at("group/people.binc")]).text();
    assert_eq!(s.run(&["restore", &at("team")]).failed().0, 3);

    // What is gone for good needs a yes
    s.run(&["delete", &at("group")]);
    assert_eq!(s.run(&["delete", &at(".trash")]).failed().0, 2);
    s.run(&["delete", &at(".trash"), "--yes"]);
    assert_eq!(s.run(&["trash", &url]).text(), "");
    assert_eq!(s.run(&["tree", &at("group/people.binc")]).failed().0, 3);
}

#[test]
fn rights() {
    let s = Script::new("rights");
    let (_server, url) = s.server();
    let url = url.replace("/recipes.binc", "");
    let folder = format!("{url}/team");
    let ran = s.run(&["rights", &folder]);
    assert!(ran.error.contains("no rights of its own"), "{}", ran.error);
    assert!(ran.output.is_empty());
    // Nobody could change them any more
    assert_eq!(s.run(&["rights", &folder, "everybody=read"]).failed().0, 6);
    assert_eq!(s.run(&["rights", &folder, "everybody"]).failed().0, 2);
    assert_eq!(s.run(&["rights", &folder, "everybody=all"]).failed().0, 2);
    assert_eq!(s.run(&["rights", "team"]).failed().0, 2);
    let set = ["rights", &folder, "everybody=manage", "group:family=read"];
    let text = "manage  everybody\nread    group:family\n";
    assert_eq!(s.run(&set).text(), text);
    assert_eq!(s.run(&["rights", &folder]).text(), text);
    s.run(&["rights", &folder, "group:family="]).text();
    let rights = s.run(&["rights", &folder, "--json"]).json();
    assert_eq!(rights.len(), 1);
    assert_eq!(rights[0]["who"], "everybody");
    assert_eq!(rights[0]["may"], "manage");
    // A name that nobody has
    let ran = s.run(&["rights", &folder, "Ann=read"]);
    assert!(ran.error.contains("Ann"), "{}", ran.error);
    assert_eq!(s.run(&["ls", &url]).text(), "team/\n");
}

#[test]
fn watching() {
    let s = Script::new("watch");
    let (_server, url) = s.server();
    s.run(&["new", &url]).text();
    let mut process = s
        .command(&["watch", &url, "-n", "2", "--json"])
        .spawn()
        .unwrap();
    let mut notes = BufReader::new(process.stderr.take().unwrap()).lines();
    assert!(notes.next().unwrap().unwrap().contains("Watching"));
    let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
    for (name, id) in [("Tomato", 1), ("Leek", 2)] {
        s.run(&["add", &url, "--name", name, "-m", name]).text();
        // At once, and not only at the end
        let line: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_eq!(
            (&line["message"], &line["kind"]),
            (&json!(name), &json!("transaction"))
        );
        assert_eq!(
            line["changes"][0],
            json!({"node": id, "text": format!("Added “{name}”")})
        );
    }
    assert!(lines.next().is_none());
    assert!(process.wait().unwrap().success());
    std::fs::write(s.folder.join("a.binc"), "").unwrap();
    assert_eq!(s.run(&["watch", "a.binc"]).code, 2);
}

#[test]
fn times() {
    let s = Script::new("times");
    s.run(&["new", "a.binc"]).text();
    let add = [
        "add",
        "a.binc",
        "--name=A",
        "due:time=2027-03-20",
        "text=2027-03-20",
    ];
    assert_eq!(s.run(&add).code, 0);
    let due = |s: &Script| s.run(&["cat", "a.binc#1", "due", "--json"]).json()[0].clone();
    assert_eq!(
        due(&s),
        json!({"version": 1, "type": "time", "value": "2027-03-20"})
    );
    // It stays a time, also of another kind, and also in JSON
    let edit =
        r#"{"op": "set", "node": 1, "attributes": {"due": "2027-01-11 18:00[Europe/Berlin]"}}"#;
    assert_eq!(run_edit(&s, "a.binc", edit).code, 0);
    assert_eq!(
        s.run(&["cat", "a.binc#1", "due"]).text(),
        "2027-01-11T18:00:00[Europe/Berlin]\n"
    );
    for wrong in ["due=soon", "due=2027-02-29", "due=2027-01-11T18:00Z[UTC]"] {
        assert_eq!(s.run(&["set", "a.binc#1", wrong]).code, 2, "{wrong}");
    }
    let text = s.run(&["cat", "a.binc#1", "text", "--json"]).json();
    assert_eq!(text[0]["type"], "string");
}

#[test]
fn export_and_import() {
    let s = Script::new("export");
    s.run(&["new", "a.binc"]).text();
    let edits = json!([
        {"op": "set", "node": 0, "name": "Everything", "attributes": {"a": 1}},
        {"op": "add", "name": "A", "type": "t", "as": "a", "tags": ["x", "y"], "attributes": {
            "u8": {"type": "u8", "value": 200}, "i64": {"type": "i64", "value": "-9223372036854775808"},
            "f32": {"type": "f32", "value": 0.1}, "nan": {"type": "f64", "value": "NaN"},
            "id": {"type": "uuid", "value": "67e55044-10b1-426f-9247-bb680e5fe0c8"},
            "image": {"type": "image", "value": "R0lGODlh"},
            "start": {"type": "time", "value": "2027-01-11T18:00:00[Europe/Berlin]"},
            "array": {"type": "array", "element": "u16", "shape": [2], "value": "AAEAAg=="}}},
        {"op": "add", "parent": "$a", "name": "\u{1b}[31m \u{9b}\u{202e} \"quoted\"\n"},
        {"op": "comment", "node": "$a", "text": "One"},
        {"op": "comment", "answers": 1, "text": "Two"},
        {"op": "resolve", "comment": 1},
    ]);
    assert_eq!(run_edit(&s, "a.binc", &edits.to_string()).code, 0);
    let export = s.run(&["export", "a.binc"]);
    export.json();
    // Nothing in it controls a terminal
    let is_safe = |c: char| c == '\n' || !c.is_control() && c != '\u{202e}';
    assert!(export.text().chars().all(is_safe));

    s.run(&["new", "b.binc"]).text();
    let imported = s.run_with(&["import", "-", "b.binc"], export.text());
    assert_eq!(imported.text(), "#1\n");
    let changes = s.run(&["diff", "a.binc", "b.binc", "--json"]).json();
    assert!(
        changes.len() == 1 && changes[0]["attribute"] == "binc.id",
        "{changes:?}"
    );
    // Without the id, everything is the same
    let lines = |doc: &str| {
        let mut lines = s.run(&["export", doc]).json();
        lines[0]["attributes"]
            .as_object_mut()
            .unwrap()
            .remove("binc.id")
            .unwrap();
        lines
    };
    assert_eq!(lines("a.binc"), lines("b.binc"));

    // A part of a document, into another node
    let part = s.run(&["export", "a.binc#/A"]);
    let imported = s.run_with(&["import", "-", "b.binc#/A"], part.text());
    assert_eq!(imported.text(), "#3\n");
    assert_eq!(s.run(&["cat", "b.binc#/A/A", "u8"]).text(), "200\n");

    // What cat prints has no contents, so nothing can get lost without a word
    let sizes = s.run(&["cat", "a.binc#/A", "--json"]);
    let ran = s.run_with(&["import", "-", "b.binc", "--json"], sizes.text());
    assert_eq!(ran.failed(), (2, "usage".to_string()));
    for wrong in [r#"{"name": 5}"#, "{", r#"{"id":1} {"id":2,"parent":7}"#] {
        let ran = s.run_with(&["import", "-", "b.binc", "--json"], wrong);
        assert_eq!(ran.failed(), (2, "usage".to_string()), "{wrong}");
    }

    std::fs::write(
        s.folder.join("a.xml"),
        r#"<list><item name="x">Text</item></list>"#,
    )
    .unwrap();
    s.run(&["new", "c.binc"]).text();
    s.run(&["import", "a.xml", "c.binc"]).text();
    assert_eq!(s.run(&["cat", "c.binc#2", "text"]).text(), "Text\n");
    std::fs::write(s.folder.join("a.xml"), "<list>").unwrap();
    assert_eq!(
        s.run(&["import", "a.xml", "c.binc", "--json"]).failed().0,
        2
    );
}

#[test]
fn output_that_nobody_reads() {
    let s = Script::new("closed");
    s.run(&["new", "a.binc"]).text();
    let many: Vec<_> = (0..20_000)
        .map(|i| json!({"op": "add", "name": i.to_string()}))
        .collect();
    assert_eq!(run_edit(&s, "a.binc", &json!(many).to_string()).code, 0);
    let mut process = s.command(&["tree", "a.binc"]).spawn().unwrap();
    let mut first = String::new();
    BufReader::new(process.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
}

#[test]
fn completion() {
    let s = Script::new("completion");
    let (server, url) = s.server();
    s.run(&["new", &url]).text();
    s.run(&["add", &url, "--name", "Soups"]).text();
    let complete = |words: &[&str]| {
        let mut command = s.command(&[&["--", "binc"], words].concat());
        // What the script for fish does
        let output = command.env("BINC_COMPLETE", "fish").output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let first = |line: &str| line.split('\t').next().unwrap().to_string();
        text.lines().map(first).collect::<Vec<_>>()
    };
    assert_eq!(complete(&["snap"]), ["snapshot"]);
    let folder = format!("binc://{}/", server.address);
    assert_eq!(complete(&["ls", &folder]), std::slice::from_ref(&url));
    assert_eq!(
        complete(&["cat", &format!("{url}#/")]),
        [format!("{url}#/Soups")]
    );
    // The scripts are changed, which only works while they are as expected
    let fish = s.run(&["completions", "fish"]);
    assert!(fish.text().contains("string unescape"));
    let zsh = s.run(&["completions", "zsh"]);
    assert!(zsh.text().contains("(Q)words") && !zsh.text().contains("*:*"));
    for shell in ["bash", "fish", "zsh", "elvish", "powershell"] {
        assert!(
            s.run(&["completions", shell])
                .text()
                .contains("BINC_COMPLETE")
        );
    }
}

/// Pass everything on to a server, until a change with this message was sent to it. Then the connection breaks, so
/// that nobody hears whether the change was made. Returns the address, and whether that has happened.
fn unreliable(
    server: SocketAddr,
    message: &'static str,
    returns: bool,
) -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    // Messages can be read there, and not on WebSocket connections
    let url = format!("binc+tcp://{}/recipes.binc", listener.local_addr().unwrap());
    let is_broken = Arc::new(AtomicBool::new(false));
    let broken = is_broken.clone();
    thread::spawn(move || {
        for client in listener.incoming() {
            let mut client = client.unwrap();
            if broken.load(Ordering::SeqCst) && !returns {
                continue;
            }
            let mut server = TcpStream::connect(server).unwrap();
            let (mut to_client, mut from_server) =
                (client.try_clone().unwrap(), server.try_clone().unwrap());
            let broken = broken.clone();
            let is_cut = Arc::new(AtomicBool::new(false));
            let cut = is_cut.clone();
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(count @ 1..) = from_server.read(&mut buffer) {
                    if !cut.load(Ordering::SeqCst) && to_client.write_all(&buffer[..count]).is_err()
                    {
                        break;
                    }
                }
                let _ = to_client.shutdown(Shutdown::Both);
            });
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(count @ 1..) = client.read(&mut buffer) {
                    let bytes = &buffer[..count];
                    let has_message = bytes
                        .windows(message.len())
                        .any(|w| w == message.as_bytes());
                    let is_first = has_message && !broken.swap(true, Ordering::SeqCst);
                    is_cut.store(is_first, Ordering::SeqCst);
                    server.write_all(bytes).unwrap();
                    if is_first {
                        // The server gets it, and answers
                        thread::sleep(std::time::Duration::from_millis(300));
                        break;
                    }
                }
                let _ = client.shutdown(Shutdown::Both);
                let _ = server.shutdown(Shutdown::Both);
            });
        }
    });
    (url, is_broken)
}

#[test]
fn the_connection_breaks_after_an_edit_was_sent() {
    let s = Script::new("broken");
    let (server, url) = s.server();
    s.run(&["new", &url]).text();
    let names = || s.run(&["tree", &url, "--json"]).json().split_off(1);

    // It connects again and finds out that the server has the change, so it isn't made twice
    let (through, is_broken) = unreliable(server.tcp_address.unwrap(), "Sent once", true);
    let ran = s.run(&["add", &through, "--name=Leek", "-m", "Sent once"]);
    assert_eq!(ran.text(), "#1\n");
    assert!(is_broken.load(Ordering::SeqCst));
    assert_eq!(names().len(), 1);

    // Without a connection, nobody can tell
    let (through, is_broken) = unreliable(server.tcp_address.unwrap(), "Sent and gone", false);
    let ran = s.run(&[
        "add",
        &through,
        "--name=Salt",
        "-m",
        "Sent and gone",
        "--json",
    ]);
    assert_eq!(ran.failed(), (8, "unclear".to_string()), "{}", ran.error);
    assert!(is_broken.load(Ordering::SeqCst));
    assert_eq!(names().len(), 2);
}

/// A plan refers to people in another document (SP17)
fn use_sources(s: &Script, place: &str) {
    let run = |arguments: &[&str]| s.run(arguments);
    let (people, plan) = (format!("{place}people.binc"), format!("{place}plan.binc"));
    let at = |doc: &str, node: &str| format!("{doc}#{node}");
    assert_eq!(run(&["new", &people]).text(), "");
    assert_eq!(run(&["new", &plan]).text(), "");
    run(&["add", &people, "--name", "Priya"]).text();
    run(&["add", &people, "--name", "Walter Sobchak"]).text();
    assert_eq!(run(&["source", &plan]).text(), "");
    let added = ["source", &plan, &people, "--name", "People"];
    assert_eq!(run(&added).text(), "1\n");
    // Adding it again changes nothing
    assert_eq!(run(&["source", &plan, &people]).text(), "1\n");
    assert_eq!(run(&["log", &plan]).text().lines().count(), 2);
    assert_eq!(run(&["source", &plan, &plan, "--json"]).code, 2);
    let source = &run(&["source", &plan, "--json"]).json()[0];
    assert_eq!(source["name"], "People");
    assert_eq!(source["address"], "people.binc");
    assert_eq!(source["elsewhere"], false);
    let found = source["place"].as_str().unwrap();
    assert!(run(&["cat", &at(found, "2")]).text().contains("Walter"));

    // With the node of a person, a text, and an attribute that has the type already
    let who = "who:reference=People#/Walter Sobchak";
    run(&["add", &plan, "--name", "Book a room", who]).text();
    run(&["add", &plan, "--name", "Pay", "who=1#1"]).text();
    let text = run(&["tree", &plan]);
    assert!(text.text().contains("who=Walter Sobchak (People#2)"));
    assert!(text.text().contains("who=Priya (People#1)"));
    assert_eq!(run(&["cat", &at(&plan, "1"), "who"]).text(), "People#2\n");
    let missing = run(&["set", &at(&plan, "1"), "who=People#/Ines", "--json"]);
    assert_eq!(missing.failed(), (3, "not_found".to_string()));
    let unknown = run(&["set", &at(&plan, "1"), "who=Nobody#1", "--json"]);
    assert_eq!(unknown.failed(), (2, "usage".to_string()));

    // Nodes of the same document, also one that is new
    let edits = r#"
        {"op": "add", "name": "Concert", "as": "game", "attributes": {"after": {"type": "reference", "value": "/Pay"}}}
        {"op": "set", "node": "/Pay", "attributes": {"before": {"type": "reference", "value": "$game"}, "who": "People#2"}}
        {"op": "add", "parent": "$game", "name": "Stage", "attributes": {"in": {"type": "reference", "node": 3}}}
    "#;
    let made = run_edit(s, &plan, edits);
    assert_eq!(made.code, 0, "{}", made.error);
    let node = &run(&["cat", &at(&plan, "/Pay"), "--json"]).json()[0]["attributes"];
    assert_eq!(node["before"]["node"], 3);
    assert_eq!(node["who"]["node"], 2);
    assert_eq!(node["who"]["source"]["name"], "People");
    assert!(
        run(&["cat", &at(&plan, "2")])
            .text()
            .contains("Concert (#3)")
    );

    // An edit can't add a source and read it at once, since nobody may have looked at the JSON
    let id = &run(&["cat", &people, "--json"]).json()[0]["attributes"]["binc.id"]["value"];
    let source = json!({"document": id, "name": "New", "address": "people.binc"});
    let reference = json!({"type": "reference", "source": source, "node": 1, "name": "Priya"});
    let first = json!({"op": "set", "node": 1, "attributes": {"a": reference}});
    let second =
        r#"{"op": "set", "node": 1, "attributes": {"b": {"type": "reference", "value": "New#1"}}}"#;
    let fresh = format!("{place}fresh.binc");
    run(&["new", &fresh]).text();
    run(&["add", &fresh]).text();
    let refused = run_edit(s, &fresh, &format!("{first}{second}"));
    assert_eq!(refused.failed(), (2, "usage".to_string()));
    assert_eq!(run_edit(s, &fresh, &first.to_string()).code, 0);
    assert_eq!(run_edit(s, &fresh, second).code, 0);
    assert_eq!(run(&["cat", &at(&fresh, "1"), "b"]).text(), "New#1\n");

    // In a copy, the references lead to the copies, and otherwise to where they did before
    let exported = run(&["export", &at(&plan, "/Concert")]);
    let lines = String::from_utf8(exported.output).unwrap();
    let copy = format!("{place}copy.binc");
    run(&["new", &copy]).text();
    run(&["add", &copy, "--name", "First"]).text();
    let imported = s.run_with(&["import", "-", &copy], &lines);
    assert_eq!(imported.text(), "#2\n");
    let stage = &run(&["cat", &at(&copy, "3"), "--json"]).json()[0]["attributes"]["in"];
    assert_eq!((&stage["node"], stage.get("source")), (&json!(2), None));
    let after = &run(&["cat", &at(&copy, "2"), "--json"]).json()[0]["attributes"]["after"];
    assert_eq!((&after["node"], &after["name"]), (&json!(2), &json!("Pay")));
    assert_eq!(after["source"]["address"], "plan.binc");
    // Back in the document that it is from, there is no source for that
    let imported = s.run_with(&["import", "-", &plan], &lines);
    assert_eq!(imported.text(), "#5\n");
    let after = &run(&["cat", &at(&plan, "5"), "--json"]).json()[0]["attributes"]["after"];
    assert_eq!((&after["node"], after.get("source")), (&json!(2), None));
    let changes = run(&["log", &plan, "--edits"]);
    assert!(changes.text().contains("Set the source “People”"));
}

#[test]
fn sources_in_files() {
    let s = Script::new("sources");
    use_sources(&s, "");

    // Something elsewhere is only opened if somebody has allowed that
    let run = |arguments: &[&str]| s.run(arguments);
    std::fs::create_dir(s.folder.join("a")).unwrap();
    run(&["new", "a/b.binc"]).text();
    run(&["source", "a/b.binc", "people.binc"]).text();
    let set = ["set", "a/b.binc", "x:reference=people#1", "--json"];
    // Adding it was a yes
    assert_eq!(run(&set).text().lines().count(), 1);
    let answers: Vec<_> = find_files(&s.folder, "sources");
    assert_eq!(answers.len(), 1, "{answers:?}");
    std::fs::remove_file(&answers[0]).unwrap();
    let set = ["set", "a/b.binc", "x:reference=people#2", "--json"];
    assert_eq!(run(&set).failed(), (2, "needs_yes".to_string()));
    run(&["source", "a/b.binc", "--allow", "people"]).text();
    run(&set).text();
    assert!(run(&["cat", "a/b.binc"]).text().contains("(people#2)"));

    // A document without an id can't be a source
    run(&["unset", "people.binc", "binc.id"]).text();
    let refused = run(&["source", "copy.binc", "people.binc", "--json"]);
    assert_eq!(refused.failed(), (6, "refused".to_string()));
}

#[test]
fn sources_on_a_server() {
    let s = Script::new("sources-server");
    let (_server, url) = s.server();
    use_sources(&s, url.strip_suffix("recipes.binc").unwrap());
}

/// All files with this name in a folder
fn find_files(folder: &std::path::Path, name: &str) -> Vec<PathBuf> {
    let mut found = vec![];
    let entries = std::fs::read_dir(folder).unwrap().flatten();
    for path in entries.map(|e| e.path()) {
        if path.is_dir() {
            found.extend(find_files(&path, name));
        } else if path.file_name().is_some_and(|n| n == name) {
            found.push(path);
        }
    }
    found
}

#[test]
fn units() {
    let s = Script::new("units");
    let run = |arguments: &[&str]| s.run(arguments);
    run(&["new", "a.binc"]).text();
    let add = [
        "add",
        "a.binc",
        "--name=Room",
        "outside=21.5",
        "count=2",
        "--unit=outside=Cel",
    ];
    assert_eq!(run(&add).text(), "#1\n");
    let node = "a.binc#1";
    assert!(run(&["cat", node]).text().contains("outside  21.5 °C\n"));
    assert!(
        run(&["tree", "a.binc"])
            .text()
            .contains("outside=21.5 °C  count=2")
    );
    // Only the number, so that a script can read it
    assert_eq!(run(&["cat", node, "outside"]).text(), "21.5\n");
    let value = json!({"version": 1, "type": "f64", "value": 21.5, "unit": "Cel"});
    assert_eq!(run(&["cat", node, "outside", "--json"]).json(), [value]);

    // It stays when the number changes, and nothing happens if it is the same
    run(&["set", node, "outside=22.5"]).text();
    assert_eq!(
        run(&["cat", node, "outside", "--json"]).json()[0]["unit"],
        "Cel"
    );
    let count = run(&["log", "a.binc"]).text().lines().count();
    run(&["set", node, "outside=22.5", "--unit=outside=Cel"]).text();
    assert_eq!(run(&["log", "a.binc"]).text().lines().count(), count);
    run(&["set", node, "--unit=count=kg"]).text();
    let edits = r#"{"op": "set", "node": 1, "attributes": {"price": {"type": "f64", "value": 12.5, "unit": "EUR"}}}"#;
    run_edit(&s, "a.binc", edits).text();

    // An export has them, and an import brings them back
    let exported = run(&["export", "a.binc"]).text().to_string();
    run(&["new", "b.binc"]).text();
    s.run_with(&["import", "-", "b.binc"], &exported).text();
    let attributes = |ran: Ran| ran.json()[0]["attributes"].clone();
    let copied = attributes(run(&["cat", "b.binc#1", "--json"]));
    assert_eq!(copied, attributes(run(&["cat", node, "--json"])));
    assert_eq!(copied["price"]["unit"], "EUR");
    assert_eq!(copied["count"]["unit"], "kg");

    run(&["snapshot", "a.binc", "Before"]).text();
    run(&["set", node, "--unit=count="]).text();
    assert!(
        attributes(run(&["cat", node, "--json"]))["count"]
            .get("unit")
            .is_none()
    );
    let changes = run(&["diff", "a.binc"]).text().to_string();
    assert!(changes.contains("unit of count: kg ➡ nothing"), "{changes}");
    let log = run(&["log", "a.binc"]).text().to_string();
    assert!(log.contains("Set"), "{log}");

    for (arguments, expected) in [
        (["set", node, "--unit=weight=kg"], (3, "not_found")),
        (["set", node, "--unit=weight"], (2, "usage")),
        (["set", node, "--unit="], (2, "usage")),
    ] {
        let mut arguments = arguments.to_vec();
        arguments.push("--json");
        let (code, kind) = run(&arguments).failed();
        assert_eq!((code, kind.as_str()), expected, "{arguments:?}");
    }
    let text = ["set", node, "note=warm", "--unit=note=kg", "--json"];
    assert_eq!(run(&text).failed(), (2, "usage".to_string()));
}

#[test]
fn exact_numbers() {
    let s = Script::new("exact numbers");
    let run = |arguments: &[&str]| s.run(arguments);
    run(&["new", "a.binc"]).text();
    let coffee = ["price:decimal=12.50", "--unit=price=EUR", "--name=Coffee"];
    run(&[&["add", "a.binc"], &coffee[..]].concat()).text();
    let node = "a.binc#1";
    let price = |of: &str| run(&["cat", of, "price"]).text().to_string();
    assert!(run(&["cat", node]).text().contains("price  12.50 EUR\n"));
    assert!(run(&["tree", "a.binc"]).text().contains("price=12.50 EUR"));
    assert_eq!(price(node), "12.50\n");
    let json = |value: &str, unit: &str, digits: u8| json!({"version": 1, "type": "i64", "value": value, "unit": unit, "digits": digits});
    let read = || run(&["cat", node, "price", "--json"]).json()[0].clone();
    assert_eq!(read(), json("12.50", "EUR", 2));

    // 20 is never 0.20
    run(&["set", node, "price=20"]).text();
    assert_eq!(read(), json("20.00", "EUR", 2));
    let edit = r#"{"op": "set", "node": 1, "attributes": {"price": 7}}"#;
    run_edit(&s, "a.binc", edit).text();
    assert_eq!(read(), json("7.00", "EUR", 2));
    run(&["set", node, "--unit=price=USD"]).text();
    assert_eq!(read(), json("7.00", "USD", 2));
    // Nothing is cut off without asking
    let too_many = run(&["set", node, "price=19.999", "--json"]).failed();
    assert_eq!(too_many, (2, "usage".to_string()));
    run(&["snapshot", "a.binc", "Before"]).text();
    run(&["set", node, "price:decimal=19.999"]).text();
    assert_eq!(read(), json("19.999", "USD", 3));
    let changes = run(&["diff", "a.binc"]).text().to_string();
    assert!(
        changes.contains("price: 7.00 USD ➡ 19.999 USD"),
        "{changes}"
    );
    assert!(
        changes.contains("USD with 2 digits ➡ USD with 3 digits"),
        "{changes}"
    );

    // The same attribute of another node has the same digits, but nobody has said that it is the same money
    run(&["add", "a.binc", "--name=Tea", "price=4"]).text();
    assert_eq!(price("a.binc#2"), "4.000\n");

    let exported = run(&["export", "a.binc"]).text().to_string();
    run(&["new", "b.binc"]).text();
    s.run_with(&["import", "-", "b.binc"], &exported).text();
    assert_eq!(price("b.binc#1"), "19.999\n");
    assert_eq!(price("b.binc#2"), "4.000\n");
    // The root has another id
    let nodes = |text: &str| text.split_once('\n').unwrap().1.to_string();
    assert_eq!(nodes(run(&["export", "b.binc"]).text()), nodes(&exported));
}
