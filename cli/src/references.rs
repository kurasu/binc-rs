//! References to nodes (SP17), as somebody types them or as they are in JSON

use crate::address::NodeRef;
use crate::output::{Failure, Result};
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::source::{Reference, Source};
use binc_repo::View;
use binc_view::references::split_reference;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

/// Find the node for a text such as `#12`, `#/Soups/Tomato` or `People#/Walter Sobchak`. The function reads a source.
pub fn find_reference(
    nodes: &NodeStore,
    labels: &HashMap<String, NodeId>,
    text: &str,
    read: impl FnOnce(&Source) -> Result<View>,
) -> Result<Reference> {
    let (id, node) = split_reference(nodes, text.trim()).map_err(Failure::usage)?;
    let node = NodeRef::parse(node)?;
    let Some((id, source)) = id.and_then(|id| Some((id, nodes.source(id)?))) else {
        return Ok(Reference::here(node.find(nodes, labels)?));
    };
    let view = read(source)?;
    let node = node.find(view.nodes(), &HashMap::new())?;
    let name = view.get(node).and_then(|n| n.get_name());
    Ok(Reference::to(id, node, name.unwrap_or_default()))
}

/// A reference in JSON
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ReferenceLine {
    /// As it is in the output, so nothing has to be found
    Whole {
        source: Option<SourceLine>,
        node: usize,
        #[serde(default)]
        name: String,
    },
    /// As somebody types it
    #[serde(skip)]
    Text(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum SourceLine {
    Id(usize),
    /// One that is added if it isn't there. Its id was that in another document.
    New {
        document: Uuid,
        #[serde(default)]
        name: String,
        #[serde(default)]
        address: String,
    },
}

/// The reference that somebody wrote, or `None` if it is another value. `known` is the type that the attribute has.
pub fn reference_line(value: &Value, known: Option<&'static str>) -> Option<Result<ReferenceLine>> {
    let object = match value {
        Value::Object(object) if object.get("type")?.as_str() == Some("reference") => object,
        Value::Object(_) => return None,
        Value::String(text) if known == Some("reference") => {
            return Some(Ok(ReferenceLine::Text(text.clone())));
        }
        Value::Number(id) if known == Some("reference") => {
            return Some(Ok(ReferenceLine::Text(format!("#{id}"))));
        }
        _ => return None,
    };
    let text = object.get("value").and_then(Value::as_str);
    Some(match (object.contains_key("node"), text) {
        (true, _) => ReferenceLine::deserialize(value).map_err(|_| {
            let text = "a reference has a node with an id, and maybe a source and a name";
            Failure::usage(text)
        }),
        (_, Some(text)) => Ok(ReferenceLine::Text(text.to_string())),
        _ => Err(Failure::usage(
            r#"a reference has a value, such as "/Soups/Tomato", or a node"#,
        )),
    })
}
