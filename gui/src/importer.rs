use binc::document::Document;
use binc::error::Error;
use binc::node_id::NodeId;
use binc::transaction::Transaction;
use std::io;
use std::io::Read;
use xml::EventReader;
use xml::reader::XmlEvent;

pub const IMPORTERS: [Importer; 1] = [Importer::Xml];

pub enum Importer {
    Xml,
}

pub trait Import {
    fn import<R: Read>(&self, reader: &mut R) -> Result<Document, Error>;
    fn get_name(&self) -> &str;
    fn file_extensions(&self) -> Vec<&str>;
}

impl Import for Importer {
    fn import<R: Read>(&self, reader: &mut R) -> Result<Document, Error> {
        match self {
            Importer::Xml => import_xml(reader),
        }
    }

    fn get_name(&self) -> &str {
        match self {
            Importer::Xml => "XML",
        }
    }

    fn file_extensions(&self) -> Vec<&str> {
        match self {
            Importer::Xml => vec!["xml"],
        }
    }
}

fn import_xml<R: Read>(reader: &mut R) -> Result<Document, Error> {
    let mut document = Document::default();
    document.transact(|tx| import_events(tx, EventReader::new(reader)))?;
    Ok(document)
}

fn import_events<R: Read>(tx: &mut Transaction, parser: EventReader<R>) -> Result<(), Error> {
    let mut parents = vec![NodeId::ROOT_NODE];

    for event in parser {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    #[test]
    fn test_import_xml() {
        let xml_data = r#"
            <root>
                <child attr="value">Text</child>
            </root>
        "#;
        let cursor = Cursor::new(xml_data);
        let mut reader = BufReader::new(cursor);

        let document = import_xml(&mut reader).unwrap();
        let root = document.find_roots()[0];
        let node = document.nodes.get(root).unwrap();
        assert_eq!(document.type_name(node.type_id), "root");
        assert_eq!(
            document.string_attribute(node.children[0], "attr"),
            Some("value")
        );
        assert_eq!(
            document.string_attribute(node.children[0], "text"),
            Some("Text")
        );

        // The import can be saved and opened again
        let mut file = vec![];
        document.write(&mut file).unwrap();
        assert!(Document::read(&mut file.as_slice()).is_ok());
    }

    #[test]
    fn broken_xml_is_an_error() {
        assert!(import_xml(&mut "<a><b></a>".as_bytes()).is_err());
    }
}
