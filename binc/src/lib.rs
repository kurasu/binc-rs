//! The binc file format: an append-only journal of operations that builds a tree of nodes.
//!
//! Start with [`document::Document`]. Edits are made in transactions:
//!
//! ```
//! use binc::document::Document;
//! use binc::new_node::NewNode;
//! use binc::node_id::ROOT;
//!
//! let mut doc = Document::default();
//! let note = doc.transact(|tx| tx.add(ROOT, NewNode::new("note").set("title", "Buy milk")))?;
//! assert_eq!(doc.nodes.node(note).unwrap().get("title"), Some("Buy milk"));
//! # Ok::<(), binc::error::Error>(())
//! ```

pub mod alias;
pub mod array;
pub mod attributes;
pub mod comments;
pub mod compact;
pub mod diff;
pub mod document;
pub mod dump;
pub mod error;
pub mod hash;
pub mod journal;
pub mod moved;
pub mod name_dictionary;
pub mod new_node;
pub mod node_id;
pub mod node_ref;
pub mod node_store;
pub mod operation;
mod packed;
mod parallel;
pub mod place;
pub mod readwrite;
pub mod repair;
pub mod replica;
mod reverse;
#[cfg(not(target_arch = "wasm32"))]
pub mod save;
pub mod shift;
pub mod source;
pub mod summary;
pub mod text;
pub mod time;
pub mod transaction;
pub mod unit;
