use binc_server::{Config, start};
use clap::Parser;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

/// Let any number of clients edit the binc documents in a directory at the same time
#[derive(Parser)]
#[command(version)]
struct Arguments {
    directory: PathBuf,

    /// The address for clients that use binc://
    #[arg(long, default_value = "127.0.0.1:2525")]
    listen: SocketAddr,

    /// The address for clients that use binc+tcp://, which is off by default
    #[arg(long)]
    listen_tcp: Option<SocketAddr>,

    /// What clients need to know to be let in. Set the variable, because others on this computer may see the
    /// arguments of a program.
    #[arg(long, env = "BINC_TOKEN", hide_env_values = true, default_value = "")]
    token: String,

    /// Let everyone in who can reach the server, even from other computers
    #[arg(long)]
    allow_everyone: bool,

    /// A web page that may connect without a token, such as https://example.com
    #[arg(long = "origin")]
    origins: Vec<String>,

    /// The size of the largest change, and of the largest file that can be uploaded, in megabytes
    #[arg(long, default_value_t = 16)]
    max_message: usize,

    #[arg(long, default_value_t = 1000)]
    max_connections: usize,
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let arguments = Arguments::parse();
    let mut addresses = [Some(arguments.listen), arguments.listen_tcp].into_iter();
    let is_public = addresses.any(|a| a.is_some_and(|a| !a.ip().is_loopback()));
    if is_public && arguments.token.is_empty() && !arguments.allow_everyone {
        eprintln!(
            "Error: other computers can reach this address, so set BINC_TOKEN, or use --allow-everyone"
        );
        return ExitCode::FAILURE;
    }

    let mut config = Config::new(arguments.directory, arguments.listen);
    config.tcp_address = arguments.listen_tcp;
    config.token = arguments.token;
    config.origins = arguments.origins;
    config.max_message = arguments.max_message << 20;
    config.max_connections = arguments.max_connections;
    let directory = config.directory.display().to_string();
    match start(config) {
        Ok(server) => {
            println!("Serving {directory} at binc://{}", server.address);
            if let Some(address) = server.tcp_address {
                println!("Serving {directory} at binc+tcp://{address}");
            }
            server.wait();
            eprintln!("Error: the server had to stop because of a bug");
        }
        Err(e) => eprintln!("Error: {directory}: {e}"),
    }
    ExitCode::FAILURE
}
