use binc::node_id::NodeId;
use binc_repo::{Event, Location, Repo};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn two_programs_edit_a_document_on_the_server() {
    let folder = std::env::temp_dir().join(format!("binc-server-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    drop(Repo::new().create().save_as(folder.join("a.binc")));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    drop(listener);
    let mut command = Command::new(env!("CARGO_BIN_EXE_cli"));
    command.arg("serve").arg(&folder).arg(&port);
    let server = Server(command.stdout(Stdio::null()).spawn().unwrap());
    let host = format!("127.0.0.1:{port}");
    let is_up = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        TcpStream::connect(&host).is_ok()
    });
    assert!(is_up);

    let address = format!("{host}/a.binc");
    let open = || Repo::new().open_old_server(&address).unwrap();
    let (first, second) = (open(), open());
    let events = second.subscribe();
    let add = |tx: &mut binc::transaction::Transaction| tx.add_node("note", NodeId::ROOT_NODE);
    let note = first.transact(add).unwrap();
    assert!(first.has_unsaved_changes());
    assert!(first.poll().is_some());
    assert!(!first.has_unsaved_changes());
    second.poll();
    assert!(second.view().get(note).is_some());
    assert_eq!(events.try_iter().collect::<Vec<_>>(), [Event::Changed]);

    // Without the server, the user finds out, and the change is kept
    drop(server);
    let third = Repo::new().open_old_server(&address);
    assert!(third.is_err());
    second.transact(add).unwrap();
    std::thread::sleep(second.poll().unwrap());
    second.poll();
    let Location::Server { problem, .. } = second.location() else {
        panic!("it is on a server");
    };
    assert!(problem.is_some() && second.has_unsaved_changes());
    std::fs::remove_dir_all(&folder).unwrap();
}
