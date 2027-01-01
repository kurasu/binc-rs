//! What applications share about the types in `docs/conventions`, where it is easy to get something wrong: when an event
//! takes place, how to change that, where it is, when somebody
//! wants to be reminded, whether the address of a bookmark can be opened, and under which name a file can be saved.
//!
//! ```
//! use binc::document::Document;
//! use binc::node_id::NodeId;
//! use binc::time::Time;
//! use binc_conventions::event::Event;
//!
//! let mut document = Document::default();
//! let lunch = document
//!     .transact(|tx| {
//!         let id = tx.add_node("binc.event", NodeId::ROOT_NODE)?;
//!         tx.set_name(id, "Lunch")?;
//!         tx.set_attribute(id, "start", "2026-01-30T12:00[Europe/Berlin]".parse::<Time>().unwrap())?;
//!         tx.set_string(id, "repeat", "FREQ=MONTHLY;BYDAY=-1FR")?;
//!         Ok(id)
//!     })
//!     .unwrap();
//!
//! let event = Event::read(&document.nodes, lunch).unwrap();
//! let third = event.times().nth(2).unwrap();
//! assert_eq!(third.start.to_string(), "2026-03-27T12:00:00[Europe/Berlin]");
//!
//! // What to show in a week, for somebody in New York
//! let (from, until) = (Time::day(2026, 3, 23).unwrap(), Time::day(2026, 3, 30).unwrap());
//! assert_eq!(event.between(&from, &until, "America/New_York"), [third]);
//! ```

pub mod bookmark;
pub mod edit;
pub mod event;
pub mod file;
pub mod place;
pub mod reminder;
mod rule;
mod zone;
