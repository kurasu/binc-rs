use binc::document::Document;
use binc::dump::{dump_info, dump_tree};
use binc::error::Problem;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::repair::repair;
use binc_login::Logins;
use binc_repo::{DocHandle, DocumentUrl, Repo, View};
use clap::{Parser, Subcommand};
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Create, view, check and copy binc documents.
///
/// A document is a file, or an address on a server such as binc://host/path. If the server needs a login, use the
/// login command first. Set BINC_TOKEN if it needs a token instead.
#[derive(Parser, Debug)]
#[command(name = "binc", version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// List the contents of a directory, which can be on a server
    List { path: String },

    /// Create an empty document
    Create { document: String },

    /// Copy a document. The copy is never written over something else.
    Copy { from: String, to: String },

    /// Print what was done with a document
    History {
        document: String,
        /// Only print this many operations
        #[arg(long)]
        last: Option<usize>,
    },

    /// Print the nodes of a document
    Tree { document: String },

    /// Log in to a server, for all programs that use binc
    Login {
        /// The address of the server, or of any document there
        address: String,
        /// Log in with a code in a browser on another device
        #[arg(long)]
        device: bool,
        /// Don't ask whether the provider is the right one
        #[arg(long)]
        yes: bool,
    },

    /// Forget the login for a server
    Logout { address: String },

    /// Check a file for problems
    Validate { path: String },

    /// Commands that the conformance suite runs, see conformance/README.md
    #[command(subcommand)]
    Conformance(Conformance),

    /// Rewrite a file from an earlier version that is no longer valid. The original is not changed.
    Repair { path: String, output: String },
}

#[derive(Subcommand, Debug)]
enum Conformance {
    /// Print the names and nodes
    Tree { path: String },

    /// Print what was found when reading the file
    Info { path: String },

    /// Read the file and write it again
    Copy { path: String, output: String },
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {}", error);
            if let Some(binc_repo::Error::LoginNeeded(_)) = error.downcast_ref() {
                eprintln!("Use this command first: binc login <address>");
            }
            ExitCode::FAILURE
        }
    }
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const PATIENCE: Duration = Duration::from_secs(30);

fn is_address(document: &str) -> bool {
    document.contains("://")
}

/// Open a document as far as possible, and print a warning if there is a problem with it
fn open(repo: &Repo, document: &str) -> Result<DocHandle> {
    let doc = repo.open(document)?;
    doc.wait(PATIENCE)?;
    if let Some(notice) = doc.notice()
        && !notice.can_overwrite()
    {
        eprintln!("Warning: {notice}");
    }
    Ok(doc)
}

/// Put a document in a new file or on a server
fn store(doc: &DocHandle, to: &str) -> Result<()> {
    if is_address(to) {
        doc.upload(to)?;
    } else if Path::new(to).exists() {
        return Err(format!("{to} exists already").into());
    } else {
        doc.save_as(to)?;
    }
    println!("Created {to}");
    Ok(())
}

fn list(repo: &Repo, path: &str) -> Result<()> {
    let mut names = vec![];
    if is_address(path) {
        let entries = repo.list(path)?.into_iter();
        names.extend(entries.map(|e| (e.name, e.is_directory)));
    } else {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with('.') {
                names.push((name, entry.path().is_dir()));
            }
        }
    }
    names.sort();
    for (name, is_directory) in names {
        println!("{name}{}", if is_directory { "/" } else { "" });
    }
    Ok(())
}

fn log_in(logins: &Logins, address: &str, device: bool, yes: bool) -> Result<()> {
    // Without the login from before, which may be the wrong one
    let mut url = DocumentUrl::parse(address)?;
    url.path = String::new();
    let info = match Repo::new().list(&url.to_string()) {
        Err(binc_repo::Error::LoginNeeded(info)) => info,
        Ok(_) => return Err("nobody has to log in to use this server".into()),
        Err(e) => return Err(e.into()),
    };
    println!(
        "The server {}:{} wants you to log in at {}",
        url.host, url.port, info.issuer
    );
    if !yes {
        print!("Is this the right place? (y/n) ");
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !["y", "yes"].contains(&answer.trim().to_lowercase().as_str()) {
            return Err(binc_login::Error::Cancelled.into());
        }
    }

    // Ctrl+C ends the program
    let never = AtomicBool::new(false);
    let name = if device || std::env::var_os("SSH_CONNECTION").is_some() {
        let login = logins.start_device(address, &info)?;
        println!("Open this page in any browser: {}", login.page());
        println!("Enter this code there: {}", login.code());
        if let Some(page) = login.page_with_code() {
            println!("This page has the code already: {page}");
        }
        login.finish(&never)?
    } else {
        let login = logins.start_browser(address, &info)?;
        match login.open() {
            Ok(()) => {
                println!("Log in on the page in the browser. If there is none, open this one:")
            }
            Err(_) => println!("Open this page in a browser on this computer:"),
        }
        println!("{}", login.url());
        login.finish(&never)?
    };
    println!("Logged in as {name}");
    if std::env::var("BINC_TOKEN").is_ok_and(|t| !t.is_empty()) {
        eprintln!("Warning: BINC_TOKEN is set, and is used instead of the login");
    }
    Ok(())
}

fn run() -> Result<()> {
    let logins = Logins::new();
    let repo = Repo::new().with_tokens(Arc::new(logins.clone()));
    if let Ok(token) = std::env::var("BINC_TOKEN") {
        repo.set_token(&token);
    }
    match Cli::parse().command {
        Commands::List { path } => list(&repo, &path)?,
        Commands::Create { document } => {
            let doc = repo.create();
            let id = Document::default().get_or_assign_id()?.to_string();
            doc.transact(|tx| tx.set_string(NodeId::ROOT_NODE, Document::ID_ATTRIBUTE, &id))?;
            store(&doc, &document)?;
        }
        Commands::Copy { from, to } => store(&open(&repo, &from)?, &to)?,
        Commands::History { document, last } => {
            let history = open(&repo, &document)?.history(last.unwrap_or(usize::MAX));
            for operation in history.done {
                println!("{operation}");
            }
        }
        Commands::Tree { document } => {
            let view = open(&repo, &document)?.view();
            print_tree(&view);
        }
        Commands::Login {
            address,
            device,
            yes,
        } => log_in(&logins, &address, device, yes)?,
        Commands::Logout { address } => {
            logins.log_out(&address)?;
            println!("Logged out");
        }
        Commands::Validate { path } => validate(&path)?,
        Commands::Conformance(command) => conformance(command)?,
        Commands::Repair { path, output } => {
            let repaired = repair(&mut File::open(path)?)?;
            for change in &repaired.changes {
                println!("{}", change);
            }
            // Never overwrites a file
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&output)?;
            repaired.document.write(&mut file)?;
            println!("Wrote {}", output);
        }
    }
    Ok(())
}

fn validate(path: &str) -> io::Result<()> {
    let loaded = Document::load(&mut File::open(path)?)?;
    let document = loaded.document;
    let id = document
        .id()
        .map_or("none".to_string(), |id| id.to_string());
    let hash: String = document.hash().iter().map(|b| format!("{b:02x}")).collect();
    println!("Document id:  {}", id);
    if let Some(kind) = document.string_attribute(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE) {
        println!("Type:         {}", kind);
    }
    println!("Operations:   {}", document.num_operations());
    println!("Transactions: {}", document.journal.transactions().count());
    println!("Nodes:        {}", document.node_count());
    println!("Hash:         {}", hash);
    if !document.is_complete() {
        println!("The file has operations that this version doesn't know");
    }

    match loaded.problem {
        None => {
            println!("No problems found");
            Ok(())
        }
        Some(problem) => {
            if matches!(problem, Problem::Invalid { .. }) && repair(&mut File::open(path)?).is_ok()
            {
                println!("This file can be fixed with the repair command");
            }
            Err(binc::error::Error::from(problem).into())
        }
    }
}

fn conformance(command: Conformance) -> io::Result<()> {
    let load = |path: &str| -> io::Result<_> { Ok(Document::load(&mut File::open(path)?)?) };
    match command {
        Conformance::Tree { path } => print!("{}", dump_tree(&load(&path)?.document.nodes)),
        Conformance::Info { path } => print!("{}", dump_info(&load(&path)?)),
        Conformance::Copy { path, output } => {
            load(&path)?.document.write(&mut File::create(output)?)?;
        }
    }
    Ok(())
}

fn label(view: &View, node: &Node) -> String {
    let mut parts = vec![];
    if node.type_id.is_some() {
        parts.push(format!("[{}]", view.type_name(node.type_id)));
    }
    parts.extend(node.name.clone());
    if parts.is_empty() {
        parts.push(format!("ID{}", node.id));
    }
    let attributes = node.attributes.iter();
    let attributes = attributes.map(|a| format!("{}: {}", view.attribute_name(a.key), a.value));
    let attributes: Vec<String> = attributes.collect();
    if !attributes.is_empty() {
        parts.push(format!("({})", attributes.join(", ")));
    }
    parts.join(" ")
}

fn print_tree(view: &View) {
    // Not recursive, since the tree can be deeper than the stack
    let mut nodes = vec![(NodeId::ROOT_NODE, 0)];
    while let Some((id, depth)) = nodes.pop() {
        if let Some(node) = view.get(id) {
            println!("{}{}", "  ".repeat(depth), label(view, node));
            nodes.extend(node.children.iter().rev().map(|child| (*child, depth + 1)));
        }
    }
}
