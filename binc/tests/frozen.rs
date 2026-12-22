//! The bytes of the operations that are frozen (SP9). Files depend on them, so **never change the expected bytes
//! here.** An operation that has to be different is a new operation with a new id.
//!
//! Those of SP10 are accepted, but not declared frozen yet.

use binc::array::{Array, Data, ElementType, Splice};
use binc::attributes::AttributeValue::{
    self, Bool, F32, F64, I8, I16, I24, I32, I64, String, U8, U16, U32, U64, Uuid,
};
use binc::attributes::{I24Ext, Image};
use binc::document::Document;
use binc::error::{Error, InvalidOperation};
use binc::node_id::NodeId;
use binc::operation::{Operation, TransactionInfo};

/// Ids that are read from old files, but are not frozen
const ONLY_READ: [u64; 4] = [16, 49, 69, 74];

fn frozen() -> Vec<(u64, Operation, &'static str)> {
    let node = NodeId::new(1);
    let name = || "a".to_string();
    let set = |value: AttributeValue| Operation::SetAttribute {
        node,
        attribute: 2,
        value,
    };
    let add = Operation::AddNode {
        id: node,
        node_type: 2,
        parent: NodeId::new(300),
        index_in_parent: 4,
    };
    let move_node = Operation::MoveNode {
        id: node,
        new_parent: NodeId::new(9000),
        index_in_new_parent: 3,
    };
    let id = uuid::Uuid::from_u128(0x0001_0203_0405_0607_0809_0a0b_0c0d_0e0f);
    let info = TransactionInfo {
        id: Some(id),
        time: 1_767_225_600_000,
        author: "ann".to_string(),
        message: "first".to_string(),
    };
    let transaction = Operation::Transaction { count: 2, info };
    let label = Operation::Transaction {
        count: 0,
        info: TransactionInfo::default(),
    };
    let hash = [7; 32];
    // The examples in SP10
    let png = Image::new(vec![0x89, b'P', b'N', b'G']).unwrap();
    let update = Operation::UpdateArray {
        node,
        attribute: 2,
        element: ElementType::U8,
        start: vec![0, 1],
        size: vec![2, 2],
        data: Data::pack(&Array::new(&[2, 2], &[7u8, 8, 9, 10]).unwrap()),
    };
    let splice = Operation::SpliceArray {
        node,
        attribute: 2,
        element: ElementType::U8,
        splice: Splice {
            axis: 1,
            start: 1,
            remove: 0,
            insert: 1,
            data: Data::pack(&Array::new(&[2], &[11u8, 12]).unwrap()),
        },
    };
    vec![
        (1, add, "fe 05 01 02 cd 60 04"),
        (2, Operation::RemoveNode { id: node }, "fd 01 01"),
        (3, move_node, "fc 05 01 ed 02 5c 03"),
        (4, Operation::SetType { node, type_id: 2 }, "fb 02 01 02"),
        (
            5,
            Operation::DefineTypeName {
                id: 1,
                name: name(),
            },
            "fa 03 01 01 61",
        ),
        (
            6,
            Operation::SetName { node, name: name() },
            "f9 03 01 01 61",
        ),
        (
            7,
            Operation::DefineAttributeName {
                id: 1,
                name: name(),
            },
            "f8 03 01 01 61",
        ),
        (8, set(Bool(true)), "f7 03 01 02 01"),
        (9, set(String(name())), "f6 04 01 02 01 61"),
        (
            10,
            Operation::RemoveAttribute { node, attribute: 2 },
            "f5 02 01 02",
        ),
        (
            20,
            Operation::DefineTagName {
                id: 0,
                name: name(),
            },
            "eb 03 00 01 61",
        ),
        (24, Operation::SetTag { node, tag: 2 }, "e7 02 01 02"),
        (25, Operation::RemoveTag { node, tag: 2 }, "e6 02 01 02"),
        (
            66,
            set(Uuid(id)),
            "bd 12 01 02 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f",
        ),
        (67, set(U8(1)), "bc 03 01 02 01"),
        (68, set(U16(1)), "bb 04 01 02 00 01"),
        (70, set(U32(1)), "b9 06 01 02 00 00 00 01"),
        (71, set(U64(1)), "b8 0a 01 02 00 00 00 00 00 00 00 01"),
        (72, set(I8(-2)), "b7 03 01 02 fe"),
        (73, set(I16(-2)), "b6 04 01 02 ff fe"),
        (75, set(I32(-2)), "b4 06 01 02 ff ff ff fe"),
        (76, set(I64(-2)), "b3 0a 01 02 ff ff ff ff ff ff ff fe"),
        (78, set(F32(1.5)), "b1 06 01 02 3f c0 00 00"),
        (79, set(F64(1.5)), "b0 0a 01 02 3f f8 00 00 00 00 00 00"),
        (
            80,
            set(AttributeValue::Binary([0, 0xff, 0x10].into())),
            "af 06 01 02 03 00 ff 10",
        ),
        (
            81,
            set(AttributeValue::Image(png)),
            "ae 08 01 02 01 04 89 50 4e 47",
        ),
        (
            82,
            set(AttributeValue::Array(
                Array::new(&[2, 3], &[1u8, 2, 3, 4, 5, 6]).unwrap(),
            )),
            "ad 0e 01 02 43 02 02 03 00 06 01 02 03 04 05 06",
        ),
        (
            82,
            set(AttributeValue::Array(
                Array::zeros(ElementType::U8, &[1080, 1920, 4]).unwrap(),
            )),
            "ad 0b 01 02 43 03 d0 6c d3 b4 04 00 00",
        ),
        (
            83,
            update,
            "ac 0e 01 02 43 02 00 02 01 02 00 04 07 08 09 0a",
        ),
        (84, splice, "ab 0b 01 02 43 01 01 00 01 00 02 0b 0c"),
        (85, set(I24([0xff, 0xff, 0xfe])), "aa 05 01 02 ff ff fe"),
        (160, label, "5f 05 00 00 00 00 00"),
        (
            160,
            transaction,
            "5f 25 02 10 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f ff 00 00 01 9b 76 da a8 00 \
             03 61 6e 6e 05 66 69 72 73 74",
        ),
        (
            161,
            Operation::Checksum { hash },
            "5e 20 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 \
             07 07 07 07",
        ),
    ]
}

fn hex(bytes: &[u8]) -> std::string::String {
    let bytes: Vec<_> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    bytes.join(" ")
}

fn bytes_of(operation: &Operation) -> Vec<u8> {
    let mut bytes = vec![];
    operation.write(&mut bytes).unwrap();
    bytes
}

fn from_hex(hex: &str) -> Vec<u8> {
    let bytes = hex.split_whitespace();
    bytes.map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
}

#[test]
fn frozen_operations_keep_their_bytes() {
    for (id, operation, expected) in frozen() {
        let mut bytes = vec![];
        operation.write(&mut bytes).unwrap();
        assert_eq!(hex(&bytes), expected, "operation {id}");
        assert_eq!(!bytes[0], id as u8);
        let read = Operation::read(&mut bytes.as_slice()).unwrap();
        let mut again = vec![];
        read.write(&mut again).unwrap();
        assert_eq!(again, bytes);
    }
}

/// Decide in SP9 or a later proposal whether a new operation is frozen
#[test]
fn every_operation_is_frozen_or_only_read() {
    let mut expected: Vec<u64> = frozen().iter().map(|(id, ..)| *id).collect();
    expected.extend(ONLY_READ);
    expected.sort();
    expected.dedup();
    assert_eq!(Operation::known_ids().collect::<Vec<_>>(), expected);
}

/// A node with a comment and two 24-bit integers, as binc-rs wrote them before
const OLD: &str = "62 69 6e 63 00 00 00 01 fe 04 01 00 00 00 ce 06 01 02 68 69 00 00 \
                   ba 06 01 01 03 00 00 07 b5 06 01 02 03 ff ff fe";

#[test]
fn old_operations_are_only_read() {
    let node = NodeId::new(1);
    let old = from_hex(OLD);
    let mut doc = Document::read(&mut old.as_slice()).unwrap();
    let count = |doc: &Document| {
        let node = doc.nodes.get(node).unwrap();
        (node.comments.comments.len(), node.attributes.len())
    };
    assert_eq!(count(&doc), (1, 2));

    // The comment and the unsigned one. The signed one is written with a new id.
    let operations = doc.journal.operations()[1..3].to_vec();
    for operation in operations {
        let result = doc.apply(operation);
        assert!(matches!(
            result,
            Err(Error::Invalid(InvalidOperation::OnlyRead))
        ));
    }
    let mut bytes = vec![];
    doc.write(&mut bytes).unwrap();
    assert_eq!(bytes, old);
    let value = doc.journal.operations()[3].clone();
    assert_eq!(hex(&bytes_of(&value)), "aa 05 01 02 ff ff fe");
    let expected = AttributeValue::int24(-2).unwrap();
    assert!(matches!(&value, Operation::SetAttribute { value: I24(v), .. } if v.to_i32() == -2));
    assert_eq!(expected.to_string(), "-2");
    assert!(AttributeValue::int24(1 << 23).is_none());

    // Undo gives them back
    doc.mark_synced();
    doc.transact(|tx| tx.remove_node(node)).unwrap();
    doc.undo();
    assert_eq!(count(&doc), (1, 2));
}
