mod server;
mod store;

use crate::store::Store;
use binc::client::Client;
use binc::document::Document;
use binc::dump::{dump_info, dump_tree};
use binc::error::Problem;
use binc::network_protocol::{NetworkRequest, NetworkResponse, RemotePath};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::repair::repair;
use clap::{Parser, Subcommand};
use std::fs::{File, OpenOptions};
use std::io;
use std::process::ExitCode;

/// A simple command line tool for creating, manipulating, viewing and serving BINC documents
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,

    /// Remote server to connect to
    #[arg(short, long)]
    remote: Option<String>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// List the contents of the path
    List { path: String },

    /// Create a new file
    CreateFile { path: String },

    /// Print the history of the document
    History { store: String },

    /// Print the document tree
    Tree { path: String },

    /// Check a file for problems
    Validate { path: String },

    /// Commands that the conformance suite runs, see conformance/README.md
    #[command(subcommand)]
    Conformance(Conformance),

    /// Rewrite a file from an earlier version that is no longer valid. The original is not changed.
    Repair { path: String, output: String },

    /// Serve the contents of the directory over a TCP socket
    Serve { path: String, port: u16 },

    /// Serve the contents of the directory over Websocket
    WsServe { path: String, port: u16 },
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
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let matches = Cli::parse();

    if let Some(remote) = matches.remote {
        println!("Connecting to remote server {}", remote);

        let mut client = Client::new(&remote)?;

        match matches.command {
            Commands::List { path } => {
                if let NetworkResponse::ListFiles { files } =
                    client.request(NetworkRequest::ListFiles { path })?
                {
                    list_files(files);
                }
            }
            Commands::CreateFile { path } => {
                if let NetworkResponse::CreateFile { result } =
                    client.request(NetworkRequest::CreateFile { path })?
                {
                    match result {
                        Ok(()) => println!("File created"),
                        Err(e) => println!("Error: {}", e),
                    }
                }
            }
            Commands::Tree { path } => {
                println!("Printing document tree for {}", path);
                if let Ok(repo) = client
                    .request(NetworkRequest::GetFileData { from: 0, path })?
                    .as_journal()
                {
                    let document = Document::new(repo)?;
                    print_tree(&document, NodeId::ROOT_NODE, 0, 0);
                }
            }
            Commands::History { store: path } => {
                println!("Listing revisions for {}", path);
                if let Ok(repo) = client
                    .request(NetworkRequest::GetFileData { from: 0, path })?
                    .as_journal()
                {
                    repo.operations().iter().for_each(|c| {
                        println!(" * {}", c);
                    });
                }
            }
            _ => {
                println!("Command not supported for remote server");
            }
        }
        return Ok(());
    }

    let store = Store::new(".");

    match matches.command {
        Commands::CreateFile { path: filename } => {
            println!("Creating file {}", filename);
            store.create_file(filename)
        }
        Commands::History { store } => {
            println!("Listing changes for store {}", store);

            let document = open(&store)?;

            for (index, c) in document.journal.operations().iter().enumerate() {
                println!("{}: {}", index + 1, c);
            }

            Ok(())
        }
        Commands::List { path } => {
            println!("Listing directory {}", path);
            list_files(Store::new(path.as_str()).list_files("".to_string())?);
            Ok(())
        }
        Commands::Tree { path: store } => {
            println!("Printing store {}", store);

            let document = open(&store)?;

            print_tree(&document, NodeId::ROOT_NODE, 0, 0);

            Ok(())
        }
        Commands::Validate { path } => validate(&path),
        Commands::Conformance(command) => conformance(command),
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
            Ok(())
        }
        Commands::Serve { path: store, port } => {
            println!("Serving store {} on port {}", store, port);
            server::server(store, port);
            Ok(())
        }
        Commands::WsServe { path: store, port } => {
            println!("Serving store {} on port {} using Websocket", store, port);
            server::ws_server(store, port);
            Ok(())
        }
    }
}

/// Open a document as far as possible, and print a warning if there is a problem with it
fn open(path: &str) -> io::Result<Document> {
    let loaded = Document::load(&mut File::open(path)?)?;
    if let Some(problem) = &loaded.problem {
        eprintln!("Warning: {}", problem);
    }
    Ok(loaded.document)
}

fn validate(path: &str) -> io::Result<()> {
    let loaded = Document::load(&mut File::open(path)?)?;
    let document = loaded.document;
    let id = document
        .id()
        .map_or("none".to_string(), |id| id.to_string());
    let hash: String = document.hash().iter().map(|b| format!("{b:02x}")).collect();
    println!("Document id:  {}", id);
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

fn list_files(files: Vec<RemotePath>) {
    for f in files {
        match f {
            RemotePath::File(file) => println!("{}", file),
            RemotePath::Directory(path) => println!("{}/", path),
        }
    }
}

fn get_label(node: &Node, index_in_parent: usize) -> String {
    let name = node.get_name();
    let type_name = node.get_type();

    if let Some(name) = name {
        if let Some(t) = type_name {
            return format!("{}: [{}] {}", index_in_parent, t, name);
        } else {
            return format!("{}: {}", index_in_parent, name);
        }
    }

    if let Some(t) = type_name {
        return format!("{}: [{}]", index_in_parent, t);
    }

    format!("{}: ID{}", index_in_parent, node.id.index())
}

fn print_tree(document: &Document, id: NodeId, depth: i32, index_in_parent: usize) {
    if let Some(node) = document.nodes.get(id) {
        let children = &node.children;
        let label = get_label(node, index_in_parent);

        for _ in 0..depth {
            print!("  ");
        }

        print!("{}", label);
        if !node.attributes.is_empty() {
            print!(" (");
            let mut first = true;
            node.attributes.iter().for_each(|a| {
                if !first {
                    print!(", ");
                }
                print!("{}: {}", a.key, a.value);
                first = false;
            });
            print!(")");
        }
        println!();

        for (index, child_id) in children.iter().enumerate() {
            print_tree(document, *child_id, depth + 1, index);
        }
    }
}
