//! What programs that show documents have in common, whether they draw in a window or in a terminal: which rows a
//! tree has, what a change is in words, and how values look. Nothing here draws.
//!
//! The texts are those of the document, so a program for the terminal has to make them safe before it prints them.

pub mod changes;
pub mod input;
pub mod moving;
pub mod past;
pub mod references;
pub mod search;
pub mod tree;
pub mod units;
pub mod values;
pub mod xml;
