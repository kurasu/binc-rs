//! On its own, because the server runs in this process, and `live.rs` starts programs. A new program can inherit a file that
//! the server has just locked, and keep it locked for a moment.

use std::fs;

/// The recorded messages of the conformance suite
#[test]
fn conforms() {
    use binc_conformance::exchange::{Exchange, MAX_MESSAGE, TOKEN, check_server};

    let folder = std::env::temp_dir().join(format!("binc-conforms-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let any_port = ([127, 0, 0, 1], 0).into();
    let mut config = binc_server::Config::new(&folder, any_port);
    config.tcp_address = Some(any_port);
    config.token = TOKEN.to_string();
    config.max_message = MAX_MESSAGE;
    let server = binc_server::start(config).unwrap();
    for file in binc_conformance::files("exchange").unwrap() {
        let exchange = Exchange::parse(&fs::read_to_string(&file).unwrap()).unwrap();
        let result = check_server(&exchange, server.tcp_address.unwrap(), &folder);
        assert!(result.is_ok(), "{}: {result:?}", file.display());
    }
    drop(server);
    fs::remove_dir_all(&folder).unwrap();
}
