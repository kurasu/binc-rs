//! Runs the provider, to try logins by hand: `cargo run -p fake-provider -- 127.0.0.1:9000 [token lifetime]`

use fake_provider::{AUDIENCE, CLIENT_ID, Provider};

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let address = args.next().unwrap_or("127.0.0.1:9000".to_string());
    let address = address.parse().map_err(std::io::Error::other)?;
    let provider = Provider::start(address)?;
    if let Some(lifetime) = args.next().and_then(|a| a.parse().ok()) {
        provider.change(|s| s.token_lifetime = lifetime);
    }
    println!("# For the file of binc-server --config\n[login]");
    println!("issuer = \"{}\"", provider.issuer);
    println!("client_id = \"{CLIENT_ID}\"\naudience = \"{AUDIENCE}\"\ngroups = [\"binc\"]");
    loop {
        std::thread::park();
    }
}
