//! Where something is: the two fields for a text and a reference to the same thing, as in `docs/conventions/about.md`, and
//! the address and position of a `binc.place`

use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_ref::NodeRef;
use binc::node_store::NodeStore;
use binc::source::Reference;
use binc::transaction::Transaction;

pub const PLACE: &str = "binc.place";
pub const ORGANIZATION: &str = "binc.organization";

/// A text, and the field next to it that refers to the same thing
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub text: &'static str,
    pub reference: &'static str,
}

/// Where an event takes place. For one of its times, ask `Occurrence::location`.
pub const LOCATION: Pair = Pair {
    text: "location",
    reference: "place",
};

/// What a person belongs to
pub const MEMBER_OF: Pair = Pair {
    text: "organization",
    reference: "member-of",
};

/// What counts of both. If the thing can be found, what to show is its name now, and otherwise the text here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named<'a> {
    pub text: &'a str,
    /// `None` if there is none, or if somebody has changed only the text later
    pub reference: Option<&'a Reference>,
}

impl Pair {
    /// `None` if neither is there, or if the text is empty
    pub fn read(self, nodes: &NodeStore, id: NodeId) -> Option<Named<'_>> {
        self.fields(nodes, id).and_then(Named::unless_empty)
    }

    /// Also an empty text, which says in a change of an event that there is none
    pub(crate) fn fields(self, nodes: &NodeStore, id: NodeId) -> Option<Named<'_>> {
        let node = nodes.node(id)?;
        let reference = node.get::<&Reference>(self.reference);
        match node.get::<&str>(self.text) {
            Some(text) => Some(Named {
                text,
                reference: reference.filter(|r| !text.is_empty() && r.name == text),
            }),
            None => reference.map(|reference| Named {
                text: &reference.name,
                reference: Some(reference),
            }),
        }
    }

    /// Set both, so that programs that only know the text show the same. The name in the reference has to be what the thing
    /// is called now. To set only a text, `Transaction::set_string` is enough.
    pub fn set(self, tx: &mut Transaction, id: NodeId, reference: Reference) -> Result<(), Error> {
        tx.set_string(id, self.text, &reference.name)?;
        tx.set_attribute(id, self.reference, reference)
    }
}

impl<'a> Named<'a> {
    pub(crate) fn unless_empty(self) -> Option<Named<'a>> {
        (!self.text.is_empty() || self.reference.is_some()).then_some(self)
    }
}

/// The nearest place that has something: the place itself, or one that it is in
fn nearest<'a, T>(
    nodes: &'a NodeStore,
    id: NodeId,
    get: impl Fn(NodeRef<'a>) -> Option<T>,
) -> Option<T> {
    let above = std::iter::successors(nodes.node(id), |node| node.parent());
    above.filter(|node| node.has_type(PLACE)).find_map(get)
}

/// The address of a place. A room has the one of its building. `None` if there is none, or if it is empty.
pub fn address(nodes: &NodeStore, place: NodeId) -> Option<&str> {
    nearest(nodes, place, |node| node.get::<&str>("address")).filter(|a| !a.is_empty())
}

/// Where a place is on a map. A room is where its building is.
pub fn position(nodes: &NodeStore, place: NodeId) -> Option<Position> {
    nearest(nodes, place, |node| Position::read(node.get("position")?))
}

/// Somewhere on the earth, in degrees and meters
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// Negative in the south
    pub latitude: f64,
    /// Negative in the west
    pub longitude: f64,
    pub altitude: Option<f64>,
}

impl Position {
    /// From a `geo:` address, such as `geo:52.5200,13.4050`. `None` if it isn't one, or if it means something else, such as
    /// a place on the moon.
    pub fn read(text: &str) -> Option<Position> {
        let (scheme, rest) = text.split_once(':')?;
        let mut parts = rest.split(';');
        let mut numbers = parts.next()?.split(',').map(number);
        let latitude = numbers.next()??;
        let longitude = numbers.next()??;
        let altitude = match numbers.next() {
            Some(altitude) => Some(altitude?),
            None => None,
        };
        let is_known = |part: &str| {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            !name.eq_ignore_ascii_case("crs") || value.eq_ignore_ascii_case("wgs84")
        };
        let is_valid = scheme.eq_ignore_ascii_case("geo")
            && numbers.next().is_none()
            && latitude.abs() <= 90.0
            && longitude.abs() <= 180.0
            && parts.all(is_known);
        is_valid.then_some(Position {
            latitude,
            longitude,
            altitude,
        })
    }
}

/// Only digits with a point, unlike `parse`, which also reads `inf` and `1e5`
fn number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    let is_number = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    (is_number(whole) && is_number(fraction)).then(|| text.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::document::Document;

    #[test]
    fn positions() {
        let read = |text| Position::read(text).map(|p| (p.latitude, p.longitude, p.altitude));
        assert_eq!(read("geo:52.52,13.405"), Some((52.52, 13.405, None)));
        assert_eq!(read("GEO:-90,180,-5.5"), Some((-90.0, 180.0, Some(-5.5))));
        assert_eq!(read("geo:1,2;CRS=wgs84;u=40"), Some((1.0, 2.0, None)));
        for wrong in [
            "",
            "geo:",
            "geo:1",
            "1,2",
            "geo:1,2,3,4",
            "geo:1,2,",
            "geo:90.1,0",
            "geo:0,-180.5",
            "geo:1.,2",
            "geo:.5,2",
            "geo:+1,2",
            "geo:1e1,2",
            "geo:inf,2",
            "geo: 1,2",
            "geo:1;2",
            "geo:1,2;crs=moon-2011",
            "geo:1,2;crs",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn both_fields() {
        let mut document = Document::default();
        let mut with = |text: Option<&str>, name: Option<&str>| {
            let id = document.transact(|tx| {
                let id = tx.add_node("binc.person", NodeId::ROOT_NODE)?;
                if let Some(name) = name {
                    let reference = Reference {
                        name: name.into(),
                        ..Reference::here(NodeId::new(1))
                    };
                    MEMBER_OF.set(tx, id, reference)?;
                    tx.remove_attribute(id, "organization")?;
                }
                if let Some(text) = text {
                    tx.set_string(id, "organization", text)?;
                }
                Ok(id)
            });
            let found = MEMBER_OF.read(&document.nodes, id.unwrap());
            found.map(|f| (f.text.to_string(), f.reference.is_some()))
        };
        let found = |text: &str, has_reference| Some((text.to_string(), has_reference));
        assert_eq!(with(None, None), None);
        assert_eq!(with(Some("Club"), None), found("Club", false));
        assert_eq!(with(Some("Club"), Some("Club")), found("Club", true));
        assert_eq!(with(Some("Club"), Some("Choir")), found("Club", false));
        assert_eq!(with(None, Some("Choir")), found("Choir", true));
        // Nobody knows what it is called, but it is there
        assert_eq!(with(None, Some("")), found("", true));
        assert_eq!(with(Some(""), Some("Choir")), None);
        assert_eq!(with(Some(""), Some("")), None);
    }
}
