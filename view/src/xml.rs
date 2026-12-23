//! Nodes from XML: the elements are nodes, with their name as the type

use binc::error::Error;
use binc::node_id::NodeId;
use binc::transaction::Transaction;
use std::io::{self, Read};
use xml::EventReader;
use xml::reader::XmlEvent;

/// Add everything in an XML file below a node
pub fn add_xml(tx: &mut Transaction, reader: impl Read, target: NodeId) -> Result<(), Error> {
    let mut parents = vec![target];

    for event in EventReader::new(reader) {
        let event = event.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let parent = *parents.last().expect("StartElement/EndElement mismatch");
        match event {
            XmlEvent::StartElement {
                name, attributes, ..
            } => {
                let node = tx.add_node(&name.local_name, parent)?;
                for attr in attributes {
                    tx.set_string(node, &attr.name.local_name, &attr.value)?;
                }
                parents.push(node);
            }
            XmlEvent::Characters(text) => {
                tx.add_node("", parent)?;
                tx.set_string(parent, "text", &text)?;
            }
            XmlEvent::EndElement { .. } => {
                parents.pop();
            }
            _ => {}
        }
    }
    Ok(())
}
