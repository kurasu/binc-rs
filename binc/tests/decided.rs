//! The bytes of the operations that are decided (SP9). Files depend on them, so **only change the expected bytes here
//! after a decision of the spec owner.** Those of v1, 1 to 9, never change.

use binc::array::{Array, Data, ElementType, Splice};
use binc::attributes::AttributeValue::{
    self, Bool, F32, F64, I8, I16, I24, I32, I64, String, U8, U16, U24, U32, U64, Uuid,
};
use binc::attributes::{I24Ext, Image, U24Ext};
use binc::comments::CommentId;
use binc::node_id::NodeId;
use binc::operation::{Operation, TransactionInfo};
use binc::source::{Reference, Source};
use binc::text::{Formats, Inherit, Text, TextId};
use binc::time::Time;
use binc::unit::Unit;

fn decided() -> Vec<(u64, Operation, &'static str)> {
    let node = NodeId::new(1);
    let name = || "a".to_string();
    let words = TextId::attribute(node, 2);
    let mut text = Text::new();
    let mut strong = Formats::default();
    strong.set(3, Some(true.into()));
    text.push("We ", Formats::default());
    text.push("go", strong);
    text.push(" home\n", Formats::default());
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
    let snapshot = Operation::Snapshot { info: info.clone() };
    let saved = Operation::Snapshot {
        info: TransactionInfo::default(),
    };
    let transaction = Operation::Transaction { count: 2, info };
    let empty = Operation::Transaction {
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
    // The examples in SP14
    let (first, second) = (CommentId::new(1), CommentId::new(2));
    let comment = |id, parent, author: &str, text: &str| Operation::AddComment {
        id,
        node,
        parent,
        time: 1_767_225_600_000,
        author: author.to_string(),
        text: text.to_string(),
    };
    let set_text = Operation::SetCommentText {
        id: second,
        time: 1_767_225_600_000,
        text: "Oat milk".to_string(),
    };
    let resolve = Operation::ResolveComment {
        id: first,
        is_resolved: true,
    };
    let remove = Operation::RemoveComment {
        id: second,
        is_removed: true,
    };
    vec![
        (
            163,
            comment(first, None, "ann", "Milk?"),
            "5c 16 01 01 00 ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 05 4d 69 6c 6b 3f",
        ),
        (
            163,
            comment(second, Some(first), "bob", "Oat"),
            "5c 14 02 01 01 ff 00 00 01 9b 76 da a8 00 03 62 6f 62 03 4f 61 74",
        ),
        (
            164,
            set_text,
            "5b 13 02 ff 00 00 01 9b 76 da a8 00 08 4f 61 74 20 6d 69 6c 6b",
        ),
        (165, resolve, "5a 02 01 01"),
        (166, remove, "59 02 02 01"),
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
        // The examples in SP21
        (
            167,
            Operation::SetUnit {
                node: NodeId::ROOT_NODE,
                attribute: 0,
                unit: "kg".into(),
            },
            "58 05 00 00 02 6b 67",
        ),
        (
            167,
            Operation::SetUnit {
                node,
                attribute: 2,
                unit: "".into(),
            },
            "58 03 01 02 00",
        ),
        // The ones in SP24, with digits behind the point
        (
            167,
            Operation::SetUnit {
                node: NodeId::ROOT_NODE,
                attribute: 0,
                unit: Unit::new("EUR", 2),
            },
            "58 07 00 00 03 45 55 52 02",
        ),
        (
            167,
            Operation::SetUnit {
                node: NodeId::ROOT_NODE,
                attribute: 0,
                unit: Unit::new("", 2),
            },
            "58 04 00 00 00 02",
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
        (69, set(U24([0xff, 0xff, 0xfe])), "ba 05 01 02 ff ff fe"),
        (74, set(I24([0xff, 0xff, 0xfe])), "b5 05 01 02 ff ff fe"),
        (
            85,
            set(Time::clock(1_799_690_400_000, "Europe/Berlin")
                .unwrap()
                .into()),
            "aa 19 01 02 02 00 00 01 a3 05 e8 31 00 0d 45 75 72 6f 70 65 2f 42 65 72 6c 69 6e",
        ),
        (
            85,
            set(Time::day(2027, 3, 20).unwrap().into()),
            "aa 0c 01 02 03 00 00 00 00 00 00 51 a1 00",
        ),
        // The examples in SP19
        (
            87,
            set(text.into()),
            "a8 16 01 02 0b 57 65 20 67 6f 20 68 6f 6d 65 0a 02 03 00 02 01 03 08 01",
        ),
        (
            88,
            Operation::SpliceText {
                text: words,
                start: 5,
                remove: 0,
                insert: "es".to_string(),
                inherit: Inherit::Before,
            },
            "a7 08 01 03 01 05 00 02 65 73",
        ),
        (
            88,
            Operation::SpliceText {
                text: TextId::name(node),
                start: 0,
                remove: 1,
                insert: "L".to_string(),
                inherit: Inherit::None,
            },
            "a7 07 01 00 00 00 01 01 4c",
        ),
        (
            89,
            Operation::FormatText {
                text: words,
                start: 3,
                length: 4,
                format: 3,
                value: None,
            },
            "a6 06 01 03 03 04 03 00",
        ),
        (
            89,
            Operation::FormatText {
                text: words,
                start: 0,
                length: 2,
                format: 3,
                value: Some(true.into()),
            },
            "a6 07 01 03 00 02 03 08 01",
        ),
        (
            90,
            Operation::MoveText {
                from: words,
                start: 6,
                length: 5,
                to: TextId::attribute(NodeId::new(7), 2),
                at: 0,
            },
            "a5 07 01 03 06 05 07 03 00",
        ),
        // The examples in SP17
        (
            33,
            Operation::SetSource {
                id: 1,
                source: Source {
                    document: uuid::Uuid::from_u128(0x818f_28ae_f280_4315_9786_79a2_55ae_4f2e),
                    name: "People".to_string(),
                    address: "people.binc".to_string(),
                },
            },
            "de 24 01 81 8f 28 ae f2 80 43 15 97 86 79 a2 55 ae 4f 2e 06 50 65 6f 70 6c 65 0b 70 65 \
             6f 70 6c 65 2e 62 69 6e 63",
        ),
        (
            86,
            Operation::SetAttribute {
                node,
                attribute: 0,
                value: Reference::to(1, NodeId::new(2), "Walter Sobchak").into(),
            },
            "a9 13 01 00 01 02 0e 57 61 6c 74 65 72 20 53 6f 62 63 68 61 6b",
        ),
        (
            86,
            Operation::SetAttribute {
                node,
                attribute: 0,
                value: Reference::here(NodeId::new(2)).into(),
            },
            "a9 05 01 00 00 02 00",
        ),
        (160, empty, "5f 05 00 00 00 00 00"),
        (162, saved, "5d 04 00 00 00 00"),
        (
            162,
            snapshot,
            "5d 24 10 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f ff 00 00 01 9b 76 da a8 00 \
             03 61 6e 6e 05 66 69 72 73 74",
        ),
        (
            160,
            transaction,
            "5f 25 02 10 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f ff 00 00 01 9b 76 da a8 00 \
             03 61 6e 6e 05 66 69 72 73 74",
        ),
        (
            161,
            Operation::Checkpoint { hash },
            "5e 20 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 \
             07 07 07 07",
        ),
    ]
}

fn hex(bytes: &[u8]) -> std::string::String {
    let bytes: Vec<_> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    bytes.join(" ")
}

#[test]
fn decided_operations_keep_their_bytes() {
    for (id, operation, expected) in decided() {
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

/// Decide in SP9 or a later proposal about a new operation
#[test]
fn every_operation_is_decided() {
    let mut expected: Vec<u64> = decided().iter().map(|(id, ..)| *id).collect();
    expected.sort();
    expected.dedup();
    assert_eq!(Operation::known_ids().collect::<Vec<_>>(), expected);
}

#[test]
fn integers_with_24_bits() {
    let value = AttributeValue::int24(-2).unwrap();
    assert!(matches!(value, I24(v) if v == [0xff, 0xff, 0xfe] && v.to_i32() == -2));
    assert_eq!(value.to_string(), "-2");
    assert!(AttributeValue::int24(1 << 23).is_none());

    let value = AttributeValue::uint24(0xfffffe).unwrap();
    assert!(matches!(value, U24(v) if v == [0xff, 0xff, 0xfe] && v.to_u32() == 0xfffffe));
    assert_eq!(value.to_string(), "16777214");
    assert!(AttributeValue::uint24(1 << 24).is_none());
}
