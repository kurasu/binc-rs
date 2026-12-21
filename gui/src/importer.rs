use binc::changes::Changes;
use binc::journal::Journal;
use binc::node_id::{NodeId, NodeIdGenerator};
use std::io;
use std::io::Read;
use xml::EventReader;
use xml::reader::XmlEvent;

pub const IMPORTERS: [Importer; 1] = [Importer::Xml];

pub enum Importer {
    Xml,
}

pub trait Import {
    fn import<R: Read>(&self, reader: &mut R) -> io::Result<Journal>;
    fn get_name(&self) -> &str;
    fn file_extensions(&self) -> Vec<&str>;
}

impl Import for Importer {
    fn import<R: Read>(&self, reader: &mut R) -> io::Result<Journal> {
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

fn import_xml<R: Read>(reader: &mut R) -> io::Result<Journal> {
    let parser = EventReader::new(reader);
    let mut changes = Changes::new();
    let mut parent_id_stack = Vec::<NodeId>::new();
    let mut count_stack = Vec::<usize>::new();
    count_stack.push(0);
    parent_id_stack.push(NodeId::ROOT_NODE);
    let mut id_provider = NodeIdGenerator::new();

    for e in parser {
        match e {
            Ok(XmlEvent::StartElement {
                name,
                attributes,
                namespace: _,
            }) => {
                let current_id = id_provider.next_id();
                let parent_id = parent_id_stack
                    .last()
                    .expect("StartElement/EndElement mismatch");
                let index_in_parent = count_stack.pop().expect("Count stack is empty");
                count_stack.push(index_in_parent + 1);
                changes.add_node(current_id, *parent_id, index_in_parent);
                changes.set_type_s(current_id, name.local_name.as_str());

                for attr in attributes {
                    changes.set_string_s(
                        current_id,
                        attr.name.local_name.as_str(),
                        attr.value.as_str(),
                    );
                }
                parent_id_stack.push(current_id);
                count_stack.push(0);
            }
            Ok(XmlEvent::Characters(text)) => {
                let parent_id = parent_id_stack
                    .last()
                    .expect("StartElement/EndElement mismatch");
                let index_in_parent = count_stack.pop().expect("Count stack is empty");
                count_stack.push(index_in_parent + 1);
                let current_id = id_provider.next_id();
                changes.add_node(current_id, *parent_id, index_in_parent);

                changes.set_string_s(*parent_id, "text", text.as_str());
            }
            Ok(XmlEvent::EndElement { name: _ }) => {
                parent_id_stack.pop();
                count_stack.pop();
            }
            Err(e) => {
                eprintln!("Error: {e}");
                break;
            }
            _ => {}
        }
    }

    Ok(Journal::from(changes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::document::Document;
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

        let result = import_xml(&mut reader);
        assert!(result.is_ok());

        let _document = Document::new(result.unwrap());
        // Add more assertions to verify the contents of the journal
    }
}
