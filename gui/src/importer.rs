use binc::error::Error;
use binc::node_id::NodeId;
use binc::transaction::Transaction;
use binc_repo::DocHandle;
use std::io;
use std::io::Read;
use xml::EventReader;
use xml::reader::XmlEvent;

pub const IMPORTERS: [Importer; 1] = [Importer::Xml];

pub enum Importer {
    Xml,
}

pub trait Import {
    /// Add everything to a document, as one transaction
    fn import<R: Read>(&self, reader: &mut R, doc: &DocHandle) -> Result<(), binc_repo::Error>;
    fn get_name(&self) -> &'static str;
    fn file_extensions(&self) -> Vec<&'static str>;
}

impl Import for Importer {
    fn import<R: Read>(&self, reader: &mut R, doc: &DocHandle) -> Result<(), binc_repo::Error> {
        match self {
            Importer::Xml => import_xml(reader, doc),
        }
    }

    fn get_name(&self) -> &'static str {
        match self {
            Importer::Xml => "XML",
        }
    }

    fn file_extensions(&self) -> Vec<&'static str> {
        match self {
            Importer::Xml => vec!["xml"],
        }
    }
}

fn import_xml<R: Read>(reader: &mut R, doc: &DocHandle) -> Result<(), binc_repo::Error> {
    doc.transact(|tx| import_events(tx, EventReader::new(reader)))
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
    use binc_repo::Repo;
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

        let doc = Repo::new().create();
        import_xml(&mut reader, &doc).unwrap();
        let document = doc.view();
        let root = document.root().children[0];
        let node = document.get(root).unwrap();
        assert_eq!(document.type_name(node.type_id), "root");
        assert_eq!(
            document.string_attribute(node.children[0], "attr"),
            Some("value")
        );
        assert_eq!(
            document.string_attribute(node.children[0], "text"),
            Some("Text")
        );
    }

    #[test]
    fn broken_xml_is_an_error() {
        let doc = Repo::new().create();
        assert!(import_xml(&mut "<a><b></a>".as_bytes(), &doc).is_err());
        assert!(doc.view().root().children.is_empty());
    }
}
