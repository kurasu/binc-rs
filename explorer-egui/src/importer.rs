use binc::node_id::NodeId;
use binc_repo::DocHandle;
use binc_view::xml::add_xml;
use std::io::Read;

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
    doc.transact(|tx| add_xml(tx, reader, NodeId::ROOT_NODE))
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
