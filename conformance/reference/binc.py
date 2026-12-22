#!/usr/bin/env python3
"""A small, complete reader of binc files. It favours clarity over speed.

It was written from the specification and the proposals, and not from binc-rs, so that the two can check
each other. It also shows what the conformance suite expects from an implementation:

    binc.py tree <file>             print the names and nodes
    binc.py info <file>             print what was found when reading the file
    binc.py copy <file> <output>    read the file and write it again
"""

import hashlib
import sys
import uuid

HEADER = b"binc\0\0\0\1"
FIRST_ALIAS = 1 << 31  # SP5
TRANSACTION, CHECKSUM = 160, 161
UUID = 66
# Operation: name, size in bytes, and whether it is signed (SP9). 69 and 74 are not part of the format.
INTEGERS = {
    67: ("u8", 1, False),
    68: ("u16", 2, False),
    70: ("u32", 4, False),
    71: ("u64", 8, False),
    72: ("i8", 1, True),
    73: ("i16", 2, True),
    75: ("i32", 4, True),
    76: ("i64", 8, True),
}
FLOATS = {78: ("f32", 4), 79: ("f64", 8)}


class Torn(Exception):
    """The data ends too early"""


class Invalid(Exception):
    """The operation is not valid (SP6)"""


class Reader:
    def __init__(self, data, position=0):
        self.data = data
        self.position = position

    def bytes(self, count):
        end = self.position + count
        if end > len(self.data):
            raise Torn
        result = self.data[self.position : end]
        self.position = end
        return result

    def varint(self, invert=0):
        def number(count):
            return int.from_bytes(bytes(b ^ invert for b in self.bytes(count)), "big")

        first = number(1)
        if first <= 204:
            return first
        if first <= 236:
            return ((first - 205) << 8) + number(1) + 204
        if first <= 252:
            return ((first - 237) << 16) + number(2) + 8396
        return number({253: 3, 254: 4, 255: 8}[first])

    def id(self):
        """The id of a node, type, attribute or tag"""
        value = self.varint()
        if value >= FIRST_ALIAS:
            raise Invalid("the id is an alias")
        return value

    def string(self):
        return self.bytes(self.varint()).decode("utf-8")


class Node:
    def __init__(self, parent, type_id=0):
        self.parent = parent
        self.type_id = type_id
        self.name = ""
        self.attributes = {}  # the type and the value, as text
        self.tags = set()
        self.children = []


class Document:
    def __init__(self):
        self.nodes = {0: Node(None)}
        self.types = {}
        self.attributes = {}
        self.tags = {}
        self.complete = True

    def node(self, node_id):
        if node_id not in self.nodes:
            raise Invalid("the node doesn't exist")
        return self.nodes[node_id]

    def insert(self, node_id, parent, index):
        siblings = self.node(parent).children
        if index > len(siblings):
            raise Invalid("the index is out of range")
        siblings.insert(index, node_id)

    def define(self, names, name_id, name):
        if any(n == name and i != name_id for i, n in names.items()):
            raise Invalid("the name is used by another id")
        names[name_id] = name

    def apply(self, operation, r):
        """May leave the document half changed if the operation is invalid"""
        if operation == 1:  # Add Node
            node_id, type_id, parent, index = r.id(), r.id(), r.id(), r.varint()
            if node_id in self.nodes:
                raise Invalid("the node exists")
            self.insert(node_id, parent, index)
            self.nodes[node_id] = Node(parent, type_id)
        elif operation == 2:  # Remove Node
            node_id = r.id()
            node = self.node(node_id)
            if node_id == 0:
                raise Invalid("the root can't be removed")
            self.node(node.parent).children.remove(node_id)
            to_remove = [node_id]
            while to_remove:
                to_remove += self.nodes.pop(to_remove.pop()).children
        elif operation == 3:  # Move Node
            node_id, parent, index = r.id(), r.id(), r.varint()
            node = self.node(node_id)
            if node_id == 0:
                raise Invalid("the root can't be moved")
            ancestor = parent
            while ancestor is not None:
                if ancestor == node_id:
                    raise Invalid("a node can't be moved into itself")
                ancestor = self.node(ancestor).parent
            self.node(node.parent).children.remove(node_id)
            self.insert(node_id, parent, index)
            node.parent = parent
        elif operation == 4:  # Set Type
            node_id, type_id = r.id(), r.id()
            self.node(node_id).type_id = type_id
        elif operation == 5:  # Define Type Name
            type_id, name = r.id(), r.string()
            if type_id == 0:
                raise Invalid("the undefined type has no name")
            self.define(self.types, type_id, name)
        elif operation == 6:  # Set Name
            node_id, name = r.id(), r.string()
            self.node(node_id).name = name
        elif operation == 7:  # Define Attribute Name
            attribute, name = r.id(), r.string()
            self.define(self.attributes, attribute, name)
        elif operation == 8:  # Set Bool
            node_id, attribute, value = r.id(), r.id(), r.bytes(1)
            self.node(node_id).attributes[attribute] = ("bool", "false" if value == b"\0" else "true")
        elif operation == 9:  # Set String
            node_id, attribute, value = r.id(), r.id(), r.string()
            self.node(node_id).attributes[attribute] = ("string", quote(value))
        elif operation == 10:  # Remove Attribute (SP2)
            node_id, attribute = r.id(), r.id()
            self.node(node_id).attributes.pop(attribute, None)
        elif operation == 20:  # Define Tag Name (SP9)
            tag, name = r.id(), r.string()
            self.define(self.tags, tag, name)
        elif operation == 24:  # Set Tag (SP9)
            node_id, tag = r.id(), r.id()
            self.node(node_id).tags.add(tag)
        elif operation == 25:  # Remove Tag (SP9)
            node_id, tag = r.id(), r.id()
            self.node(node_id).tags.discard(tag)
        elif operation == UUID:  # Set UUID (SP9)
            node_id, attribute, value = r.id(), r.id(), r.bytes(16)
            self.node(node_id).attributes[attribute] = ("uuid", str(uuid.UUID(bytes=value)))
        elif operation in INTEGERS:  # Set an integer (SP9)
            kind, size, signed = INTEGERS[operation]
            node_id, attribute, value = r.id(), r.id(), r.bytes(size)
            number = int.from_bytes(value, "big", signed=signed)
            self.node(node_id).attributes[attribute] = (kind, str(number))
        elif operation in FLOATS:  # Set a float (SP9)
            kind, size = FLOATS[operation]
            node_id, attribute, value = r.id(), r.id(), r.bytes(size)
            self.node(node_id).attributes[attribute] = (kind, value.hex())
        elif not 160 <= operation <= 191:  # SP8
            self.complete = False


def read_transaction(r):
    """Read the header (SP1), and return the number of operations"""
    count = r.varint()
    if len(r.bytes(r.varint())) not in (0, 16):
        raise Invalid("the transaction id has the wrong size")
    r.varint(), r.string(), r.string()  # time, author, message
    return count


class File:
    def __init__(self, data):
        if data[: len(HEADER)] != HEADER:
            raise SystemExit("not a binc file, or an unsupported version")
        self.data = data
        self.problem = "none"
        wrong_checksum = None

        # Read as far as possible. `boundary` is the end of the last complete transaction.
        document = Document()
        position = len(HEADER)
        digest = hashlib.sha256(HEADER).digest()
        revision = transactions = missing = 0
        boundary = (position, digest, revision, transactions)
        while position < len(data):
            try:
                frame = Reader(data, position)
                operation = frame.varint(invert=0xFF)
                content = Reader(frame.bytes(frame.varint()))
            except Torn:
                self.problem = "torn"
                break

            revision += 1
            try:
                count = 0
                if operation == TRANSACTION:
                    count = read_transaction(content)
                    if missing:
                        raise Invalid("a transaction in a transaction")
                elif operation == CHECKSUM:
                    if content.bytes(32) != digest and wrong_checksum is None:
                        wrong_checksum = (position, revision)
                else:
                    document.apply(operation, content)
            except (Invalid, Torn, UnicodeDecodeError):
                self.problem = f"invalid {revision}"
                break

            digest = hashlib.sha256(digest + data[position : frame.position]).digest()
            position = frame.position
            if missing:
                missing -= 1
            else:
                missing = count
                transactions += 1
            if not missing:
                boundary = (position, digest, revision, transactions)

        if missing and self.problem == "none":
            self.problem = "torn"
        self.length, self.hash, self.revision, self.transactions = boundary
        # Leave out the last transaction if it was not complete, or not valid
        is_whole = position == self.length and not self.problem.startswith("invalid")
        self.document = document if is_whole else self.replay()
        if wrong_checksum and wrong_checksum[0] < self.length:
            self.problem = f"checksum {wrong_checksum[1]}"

    def replay(self):
        document = Document()
        r = Reader(self.data[: self.length], len(HEADER))
        while r.position < self.length:
            operation = r.varint(invert=0xFF)
            document.apply(operation, Reader(r.bytes(r.varint())))
        return document

    def info(self):
        yield f"problem {self.problem}"
        yield f"complete {'yes' if self.document.complete else 'no'}"
        yield f"revision {self.revision}"
        yield f"transactions {self.transactions}"
        yield f"length {self.length}"
        yield f"hash {self.hash.hex()}"

    def tree(self):
        d = self.document
        for kind, names in (("type", d.types), ("attribute", d.attributes), ("tag", d.tags)):
            for name_id, name in sorted(names.items()):
                yield f"{kind} {name_id} {quote(name)}"
        to_print = [(0, "")]
        while to_print:
            node_id, indent = to_print.pop()
            node = self.document.nodes[node_id]
            type_id = f" type {node.type_id}" if node.type_id else ""
            name = f" name {quote(node.name)}" if node.name else ""
            yield f"{indent}node {node_id}{type_id}{name}"
            for attribute, (kind, value) in sorted(node.attributes.items()):
                yield f"{indent} set {attribute} {kind} {value}"
            for tag in sorted(node.tags):
                yield f"{indent} tag {tag}"
            to_print += [(child, indent + " ") for child in reversed(node.children)]


def quote(text):
    def escape(c):
        if c in '"\\':
            return "\\" + c
        return f"\\x{ord(c):02x}" if ord(c) < 32 or ord(c) == 127 else c

    return '"' + "".join(map(escape, text)) + '"'


def main():
    if len(sys.argv) not in (3, 4) or sys.argv[1] not in ("tree", "info", "copy"):
        raise SystemExit(__doc__)
    with open(sys.argv[2], "rb") as f:
        file = File(f.read())
    if sys.argv[1] == "copy":
        with open(sys.argv[3], "wb") as f:
            f.write(file.data[: file.length])
        return
    lines = file.tree() if sys.argv[1] == "tree" else file.info()
    sys.stdout.buffer.write("".join(line + "\n" for line in lines).encode("utf-8"))


if __name__ == "__main__":
    main()
