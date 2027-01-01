use binc::compact::parse_age;
use binc_protocol::rights::{Right, RightsConfig};
use binc_server::{Config, LoginConfig, start};
use clap::Parser;
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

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

    /// A file with settings, such as the login, see docs/login.md
    #[arg(long)]
    config: Option<PathBuf>,

    /// Let everyone in who can reach the server, even from other computers
    #[arg(long)]
    allow_everyone: bool,

    /// A web page that may connect without a token, such as https://example.com
    #[arg(long = "origin")]
    origins: Vec<String>,

    /// The size of the largest change, and of the largest file that can be uploaded, in megabytes
    #[arg(long, default_value_t = 16)]
    max_message: usize,

    /// The size of the largest array in a document, without compression, in megabytes
    #[arg(long, default_value_t = 1024)]
    max_array: usize,

    #[arg(long, default_value_t = 1000)]
    max_connections: usize,

    /// Remove the history of documents that is older than this, such as 30d, 8w, 6m (months) or 1y. Nobody can undo
    /// that. By default, everything is kept.
    #[arg(long, value_name = "AGE", value_parser = age)]
    keep_history: Option<Duration>,

    /// Remove documents for good that were deleted longer ago than this, such as 30d. By default, they stay in the trash
    /// until somebody removes them there.
    #[arg(long, value_name = "AGE", value_parser = age)]
    keep_trash: Option<Duration>,
}

fn age(text: &str) -> Result<Duration, String> {
    let age = parse_age(text).filter(|age| *age > 0);
    let age = age.ok_or("expected something like 30d, 8w, 6m or 1y")?;
    Ok(Duration::from_millis(age))
}

/// The file for `--config`
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    login: Option<LoginConfig>,
    #[serde(default)]
    rights: RightsSettings,
}

/// Who may do what where no folder has rights of its own
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RightsSettings {
    /// For everybody: `none`, `read` or `write`, which is the default
    default: Option<String>,
    /// Members of these groups may manage everything
    #[serde(default)]
    manager_groups: Vec<String>,
    /// And so may people with these ids, which are not their names
    #[serde(default)]
    manager_users: Vec<String>,
}

impl RightsSettings {
    fn config(self) -> Result<RightsConfig, String> {
        let default = match self.default.as_deref() {
            Some("none") => Right::None,
            Some("read") => Right::Read,
            Some("write") | None => Right::Write,
            Some(other) => {
                let text = "the default right has to be none, read or write, and not";
                return Err(format!("{text} {other}"));
            }
        };
        Ok(RightsConfig {
            default,
            manager_groups: self.manager_groups,
            manager_users: self.manager_users,
        })
    }
}

fn read_settings(path: &Path) -> Result<Settings, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string());
    let settings = text.and_then(|t| toml::from_str(&t).map_err(|e| e.to_string()));
    settings.map_err(|e| format!("{}: {e}", path.display()))
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let arguments = Arguments::parse();
    let mut addresses = [Some(arguments.listen), arguments.listen_tcp].into_iter();
    let is_public = addresses.any(|a| a.is_some_and(|a| !a.ip().is_loopback()));
    let settings = match arguments.config.as_deref().map(read_settings).transpose() {
        Ok(settings) => settings.unwrap_or_default(),
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let rights = match settings.rights.config() {
        Ok(rights) => rights,
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let is_open = arguments.token.is_empty() && settings.login.is_none();
    if settings.login.is_some() && arguments.allow_everyone {
        eprintln!("Error: --allow-everyone doesn't go together with a login");
        return ExitCode::FAILURE;
    }
    if is_public && is_open && !arguments.allow_everyone {
        eprintln!(
            "Error: other computers can reach this address, so set BINC_TOKEN, use --config with a login, or \
             use --allow-everyone"
        );
        return ExitCode::FAILURE;
    }

    let mut config = Config::new(arguments.directory, arguments.listen);
    config.tcp_address = arguments.listen_tcp;
    config.token = arguments.token;
    config.login = settings.login;
    config.rights = rights;
    config.origins = arguments.origins;
    config.max_message = arguments.max_message << 20;
    config.max_array = arguments.max_array.saturating_mul(1 << 20);
    config.max_connections = arguments.max_connections;
    config.keep_history = arguments.keep_history;
    config.keep_trash = arguments.keep_trash;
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
