#!/usr/bin/env python3
"""A small, complete reader of binc files. It favours clarity over speed.

It was written from the specification and the proposals, and not from binc-rs, so that the two can check
each other. It also shows what the conformance suite expects from an implementation:

    binc.py tree <file>             print the names and nodes
    binc.py info <file>             print what was found when reading the file
    binc.py copy <file> <output>    read the file and write it again
"""

import hashlib
import itertools
import math
import sys
import uuid
from compression import zstd
from datetime import date

from blake3 import blake3

HEADER = b"binc\0\0\0\1"
FIRST_ALIAS = 1 << 31  # SP5
TRANSACTION, CHECKPOINT, SNAPSHOT = 160, 161, 162
UUID = 66
# Operation: name, size in bytes, and whether it is signed (SP9, and SP10 for 69 and 74)
INTEGERS = {
    67: ("u8", 1, False),
    68: ("u16", 2, False),
    69: ("u24", 3, False),
    70: ("u32", 4, False),
    71: ("u64", 8, False),
    72: ("i8", 1, True),
    73: ("i16", 2, True),
    74: ("i24", 3, True),
    75: ("i32", 4, True),
    76: ("i64", 8, True),
}
FLOATS = {78: ("f32", 4), 79: ("f64", 8)}
# The elements of arrays have the numbers of the operations above (SP10): name and size in bytes
ELEMENTS = {8: ("bool", 1), 77: ("f16", 2)} | {n: (i[0], i[1]) for n, i in INTEGERS.items()} | FLOATS
LARGEST_ARRAY = (1 << 63) - 1  # SP10, in bytes
BLOCK = 1 << 18  # The elements in a compressed block
EPOCH = date(1970, 1, 1).toordinal()
# Times (SP16): the numbers that are valid, for each kind. 5 and 6 are lengths, and others are from later versions.
DAY = 86_400_000
FIRST, LAST = date(1, 1, 1).toordinal() - EPOCH, date(9999, 12, 31).toordinal() - EPOCH
TIMES = {
    1: range(FIRST * DAY, (LAST + 1) * DAY),
    2: range(FIRST * DAY, (LAST + 1) * DAY),
    3: range(FIRST, LAST + 1),
    4: range(date(2000, 1, 1).toordinal() - EPOCH, date(2001, 1, 1).toordinal() - EPOCH),
}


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
        """The id of a node, type, attribute, tag or comment"""
        value = self.varint()
        if value >= FIRST_ALIAS:
            raise Invalid("the id is an alias")
        return value

    def field(self):
        """Which text of a node (SP19): 0 is its name, and an attribute is its id + 1"""
        value = self.varint()
        if value > FIRST_ALIAS:
            raise Invalid("the id is an alias")
        return value

    def flag(self):
        value = self.bytes(1)[0]
        if value > 1:
            raise Invalid("neither 0 nor 1")
        return value == 1

    def string(self):
        return self.bytes(self.varint()).decode("utf-8")


def decompress(frame, length):
    """The content of exactly one frame of Zstandard, without a dictionary, and with a window of at most 8 MB"""
    if len(frame) < 6 or frame[:4] != bytes.fromhex("28b52ffd") or frame[4] & 0b1011:
        raise Invalid("not a frame, or one with a dictionary")
    if not frame[4] & 0x20 and frame[5] > 13 << 3:
        raise Invalid("the window is too large")
    try:
        if zstd.get_frame_info(frame).decompressed_size not in (None, length):
            raise Invalid("the wrong number of elements")
        stream = zstd.ZstdDecompressor()
        content = stream.decompress(frame, length + 1)
        # It may need another call to see the end
        if not stream.eof and not stream.needs_input:
            content += stream.decompress(b"", 1)
    except zstd.ZstdError:
        raise Invalid("damaged data")
    if not stream.eof or stream.unused_data or len(content) != length:
        raise Invalid("not one complete frame with all elements")
    return content


def add_differences(block, width, distance):
    """The first bytes of all elements come first, then the second ones, and so on"""
    count = len(block) // width
    planes = [block[i * count : (i + 1) * count] for i in range(width)]
    elements = []
    for i, element in enumerate(zip(*planes)):
        before = elements[i - distance] if i >= distance else 0
        elements.append((int.from_bytes(element, "big") + before) % (1 << 8 * width))
    return b"".join(e.to_bytes(width, "big") for e in elements)


class Array:
    """The value of an attribute (SP10). The elements are bytes, where the last dimension changes fastest."""

    def __init__(self, element, sizes, elements):
        self.element = element
        self.sizes = sizes
        self.elements = elements

    @staticmethod
    def element_size(element):
        if element not in ELEMENTS:
            raise Invalid("unknown element type")
        return ELEMENTS[element][1]

    @staticmethod
    def length(element, sizes):
        """The number of bytes"""
        size = Array.element_size(element)
        if any(s > LARGEST_ARRAY for s in sizes) or math.prod(sizes) * size > LARGEST_ARRAY:
            raise Invalid("the array is too large")
        return math.prod(sizes) * size

    @staticmethod
    def read_elements(r, element, length):
        compression, content = r.varint(), r.bytes(r.varint())
        if compression == 0:
            if content == b"":
                return bytearray(length)
            if len(content) != length:
                raise Invalid("the wrong number of elements")
            return bytearray(content)
        if compression not in (1, 2):
            raise Invalid("unknown compression")
        blocks, width = Reader(content), Array.element_size(element)
        if compression == 2:
            distance = blocks.varint()
            if distance == 0:
                raise Invalid("a difference to itself")
        result = bytearray()
        while len(result) < length:
            size = min(BLOCK * width, length - len(result))
            block = decompress(blocks.bytes(blocks.varint()), size)
            result += block if compression == 1 else add_differences(block, width, distance)
        if blocks.position < len(content):
            raise Invalid("more blocks than elements")
        return result

    @staticmethod
    def read(r):
        element, count = r.varint(), r.varint()
        if not 1 <= count <= 8:
            raise Invalid("not 1 to 8 dimensions")
        sizes = [r.varint() for _ in range(count)]
        return Array(element, sizes, Array.read_elements(r, element, Array.length(element, sizes)))

    def update(self, r):
        element, count = r.varint(), r.varint()
        if element != self.element or count != len(self.sizes):
            raise Invalid("another kind of array")
        ranges = [(r.varint(), r.varint()) for _ in range(count)]
        if any(start + size > whole for (start, size), whole in zip(ranges, self.sizes)):
            raise Invalid("the range is outside")
        new = Array.read_elements(r, element, Array.length(element, [size for _, size in ranges]))
        if not new:
            return
        # The position of every row in the array, in bytes
        step = Array.element_size(element)
        positions = [0]
        for i in reversed(range(count)):
            start, size = ranges[i]
            if i == count - 1:
                row = size * step
                positions = [start * step]
            else:
                positions = [(start + n) * step + p for n in range(size) for p in positions]
            step *= self.sizes[i]
        for n, position in enumerate(positions):
            self.elements[position : position + row] = new[n * row : (n + 1) * row]

    def splice(self, r):
        element, axis, start, remove, insert = (r.varint() for _ in range(5))
        if element != self.element or axis >= len(self.sizes):
            raise Invalid("another kind of array")
        if start + remove > self.sizes[axis]:
            raise Invalid("the elements to remove are outside")
        before, after = self.sizes[:axis], self.sizes[axis + 1 :]
        size = self.sizes[axis] - remove + insert
        sizes = before + [size] + after
        Array.length(element, sizes)
        new = Array.read_elements(r, element, Array.length(element, before + [insert] + after))
        # What one step along the axis has, in bytes
        step = math.prod(after) * Array.element_size(element)
        old_size = self.sizes[axis] * step
        result = bytearray()
        for n in range(math.prod(before) if step else 0):
            old = self.elements[n * old_size : (n + 1) * old_size]
            result += old[: start * step]
            result += new[n * insert * step : (n + 1) * insert * step]
            result += old[(start + remove) * step :]
        self.sizes, self.elements = sizes, result

    def __str__(self):
        sizes = "x".join(map(str, self.sizes))
        return f"{ELEMENTS[self.element][0]} {sizes} {describe(self.elements)}"


class Text:
    """Characters in UTF-8, and the formats of every byte (SP19). A string is one that has none."""

    def __init__(self, data, formats, has_formats=True):
        self.data = data
        self.formats = formats
        self.has_formats = has_formats

    @staticmethod
    def of_string(string):
        data = string.encode("utf-8")
        return Text(data, [{}] * len(data), False)

    def check(self, start, length):
        """Both ends have to be between two characters"""
        for position in (start, start + length):
            is_inside = position < len(self.data) and self.data[position] & 0xC0 == 0x80
            if position > len(self.data) or is_inside:
                raise Invalid("not a position in the text")

    def replace(self, start, length, other):
        self.data = self.data[:start] + other.data + self.data[start + length :]
        self.formats = self.formats[:start] + other.formats + self.formats[start + length :]

    def splice(self, start, remove, insert, inherit):
        self.check(start, remove)
        neighbour = {0: -1, 1: start - 1, 2: start}[inherit]
        formats = self.formats[neighbour] if 0 <= neighbour < len(self.formats) else {}
        self.replace(start, remove, Text(insert, [formats] * len(insert)))

    def __str__(self):
        result = quote(self.data.decode("utf-8"))
        start = 0
        for formats, group in itertools.groupby(self.formats):
            length = len(list(group))
            if formats:
                values = "".join(f" {name}={show(*formats[name])}" for name in sorted(formats))
                result += f" {start}+{length}{values}"
            start += length
        return result


class Node:
    def __init__(self, parent, type_id=0):
        self.parent = parent
        self.type_id = type_id
        self.name = ""
        self.attributes = {}  # the type, and the value as text or an Array
        self.units = {}  # the code and the digits behind the point, by the attribute (SP21, SP24)
        self.tags = set()
        self.children = []


class Comment:
    def __init__(self, r, nodes, comments):
        self.id, self.node, self.parent = r.id(), r.id(), r.id()
        self.time, self.author, self.text = r.varint(), r.string(), r.string()
        self.edited = 0
        self.resolved = self.removed = False
        if self.id == 0 or self.id in comments:
            raise Invalid("not the id for a new comment")
        if self.node not in nodes:
            raise Invalid("the node doesn't exist")
        if self.parent:
            parent = comments.get(self.parent)
            if not parent or parent.id > self.id or parent.node != self.node:
                raise Invalid("not an earlier comment on the same node")

    def __str__(self):
        parent = f" parent {self.parent}" if self.parent else ""
        time = f" time {self.time}" if self.time else ""
        edited = f" edited {self.edited}" if self.edited else ""
        flags = " resolved" * self.resolved + " removed" * self.removed
        content = f"author {quote(self.author)} text {quote(self.text)}"
        return f"comment {self.id} node {self.node}{parent}{time} {content}{edited}{flags}"


class Document:
    def __init__(self):
        self.nodes = {0: Node(None)}
        self.types = {}
        self.attributes = {}
        self.tags = {}
        self.comments = {}
        self.sources = {}  # the id of the document, the name and the address
        self.complete = True

    def node(self, node_id):
        if node_id not in self.nodes:
            raise Invalid("the node doesn't exist")
        return self.nodes[node_id]

    def comment(self, comment_id):
        if comment_id not in self.comments:
            raise Invalid("the comment doesn't exist")
        return self.comments[comment_id]

    def insert(self, node_id, parent, index):
        siblings = self.node(parent).children
        if index > len(siblings):
            raise Invalid("the index is out of range")
        siblings.insert(index, node_id)

    def define(self, names, name_id, name):
        if any(n == name and i != name_id for i, n in names.items()):
            raise Invalid("the name is used by another id")
        names[name_id] = name

    def read_value(self, operation, r):
        """The type of a value, and the value"""
        if operation == 8:
            return "bool", "false" if r.bytes(1) == b"\0" else "true"
        if operation == 9:
            return "string", r.string()
        if operation == UUID:  # SP9
            return "uuid", str(uuid.UUID(bytes=r.bytes(16)))
        if operation in INTEGERS:  # SP9
            kind, size, signed = INTEGERS[operation]
            return kind, str(int.from_bytes(r.bytes(size), "big", signed=signed))
        if operation in FLOATS:  # SP9
            kind, size = FLOATS[operation]
            return kind, r.bytes(size).hex()
        if operation == 80:  # Binary data (SP10)
            return "binary", describe(r.bytes(r.varint()))
        if operation == 81:  # An image (SP10)
            return "image", f"{r.varint()} {describe(r.bytes(r.varint()))}"
        if operation == 82:  # An array (SP10)
            return "array", Array.read(r)
        if operation == 85:  # A time (SP16)
            kind, value, zone = r.varint(), int.from_bytes(r.bytes(8), "big", signed=True), r.string()
            if kind in TIMES and value not in TIMES[kind]:
                raise Invalid("the time is out of range")
            if zone and kind in (1, 3, 4, 5, 6):
                raise Invalid("only a time on the clock has a zone")
            return "time", f"{kind} {value} {quote(zone)}" if zone else f"{kind} {value}"
        if operation == 86:  # A reference (SP17)
            source, target, name = r.id(), r.id(), r.string()
            if source and source not in self.sources:
                raise Invalid("the source doesn't exist")
            return "reference", f"{source} {target} {quote(name)}" if name else f"{source} {target}"
        if operation == 87:  # A text (SP19)
            data = r.bytes(r.varint())
            data.decode("utf-8")
            text = Text(data, [{}] * len(data))
            start = 0
            for _ in range(r.varint()):
                length = r.varint()
                text.check(start, length)
                formats = {}
                for _ in range(r.varint()):
                    name, kind = r.id(), r.varint()
                    formats[name] = self.read_format(kind, r)
                text.formats[start : start + length] = [formats] * length
                start += length
            return "text", text
        raise Invalid("not a value")

    def read_format(self, kind, r):
        if kind in (80, 81, 82, 87):
            raise Invalid("a format can't have this type")
        return self.read_value(kind, r)

    def text(self, node_id, field):
        """The name of a node, or one of its attributes, if that has characters (SP19)"""
        node = self.node(node_id)
        if field == 0:
            return Text.of_string(node.name)
        kind, value = node.attributes.get(field - 1, (None, None))
        if kind == "string":
            return Text.of_string(value)
        if kind != "text":
            raise Invalid("not a text")
        return value

    def set_text(self, node_id, field, text):
        node = self.node(node_id)
        if field == 0:
            node.name = text.data.decode("utf-8")
        elif text.has_formats:
            node.attributes[field - 1] = ("text", text)
        else:
            node.attributes[field - 1] = ("string", text.data.decode("utf-8"))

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
        elif operation in (8, 9, UUID, 80, 81, 82, 85, 86, 87) or operation in INTEGERS or operation in FLOATS:
            node_id, attribute = r.id(), r.id()
            value = self.read_value(operation, r)
            self.node(node_id).attributes[attribute] = value
        elif operation == 10:  # Remove Attribute (SP2)
            node_id, attribute = r.id(), r.id()
            self.node(node_id).attributes.pop(attribute, None)
            self.node(node_id).units.pop(attribute, None)
        elif operation == 20:  # Define Tag Name (SP9)
            tag, name = r.id(), r.string()
            self.define(self.tags, tag, name)
        elif operation == 24:  # Set Tag (SP9)
            node_id, tag = r.id(), r.id()
            self.node(node_id).tags.add(tag)
        elif operation == 25:  # Remove Tag (SP9)
            node_id, tag = r.id(), r.id()
            self.node(node_id).tags.discard(tag)
        elif operation == 33:  # Set Source (SP17)
            source, document, name, address = r.id(), r.bytes(16), r.string(), r.string()
            if source == 0:
                raise Invalid("0 is this document")
            if any((i == source) != (d == document) for i, (d, _, _) in self.sources.items()):
                raise Invalid("a source is always the same document, and no other one is")
            self.sources[source] = (document, name, address)
        elif operation in (83, 84):  # Update Array and Splice Array (SP10)
            node_id, attribute = r.id(), r.id()
            _, array = self.node(node_id).attributes.get(attribute, (None, None))
            if not isinstance(array, Array):
                raise Invalid("the attribute is not an array")
            array.update(r) if operation == 83 else array.splice(r)
        elif operation == 88:  # Splice Text (SP19)
            node_id, field, inherit = r.id(), r.field(), r.varint()
            start, remove, insert = r.varint(), r.varint(), r.bytes(r.varint())
            insert.decode("utf-8")
            if inherit > 2:
                raise Invalid("unknown way to inherit formats")
            text = self.text(node_id, field)
            text.splice(start, remove, insert, inherit)
            self.set_text(node_id, field, text)
        elif operation == 89:  # Format Text (SP19)
            node_id, field, start, length = r.id(), r.field(), r.varint(), r.varint()
            name, kind = r.id(), r.varint()
            value = self.read_format(kind, r) if kind else None
            text = self.text(node_id, field)
            if not text.has_formats:
                raise Invalid("a string has no formats")
            text.check(start, length)
            for i in range(start, start + length):
                formats = {k: v for k, v in text.formats[i].items() if k != name}
                text.formats[i] = formats | {name: value} if value else formats
        elif operation == 90:  # Move Text (SP19)
            source = r.id(), r.field()
            start, length = r.varint(), r.varint()
            target = r.id(), r.field()
            at = r.varint()
            if source == target:
                raise Invalid("a text can't be moved into itself")
            text = self.text(*source)
            text.check(start, length)
            part = Text(text.data[start : start + length], text.formats[start : start + length], text.has_formats)
            node_id, field = target
            if field and field - 1 not in self.node(node_id).attributes:
                self.set_text(node_id, field, Text(b"", [], text.has_formats))
            other = self.text(*target)
            other.check(at, 0)
            if other.has_formats != text.has_formats:
                raise Invalid("one is a text, and the other one a string")
            text.replace(start, length, Text(b"", [], text.has_formats))
            other.replace(at, 0, part)
            self.set_text(*source, text)
            self.set_text(*target, other)
        elif operation == 163:  # Add Comment (SP14)
            comment = Comment(r, self.nodes, self.comments)
            self.comments[comment.id] = comment
        elif operation == 164:  # Set Comment Text (SP14)
            comment_id, time, text = r.id(), r.varint(), r.string()
            comment = self.comment(comment_id)
            comment.edited, comment.text = time, text
        elif operation == 165:  # Resolve Comment (SP14)
            comment_id, resolved = r.id(), r.flag()
            self.comment(comment_id).resolved = resolved
        elif operation == 166:  # Remove Comment (SP14)
            comment_id, removed = r.id(), r.flag()
            self.comment(comment_id).removed = removed
        elif operation == 167:  # Set Unit (SP21), with the digits behind the point (SP24)
            node_id, attribute, unit = r.id(), r.id(), r.string()
            digits = r.bytes(1)[0] if r.position < len(r.data) else 0
            node = self.node(node_id)
            if attribute in node.attributes:
                node.units[attribute] = (unit, digits)
        elif not 160 <= operation <= 191:  # SP8
            self.complete = False


def read_transaction(r):
    """Read the header (SP1), and return the number of operations"""
    count = r.varint()
    read_info(r)
    return count


def read_info(r):
    if len(r.bytes(r.varint())) not in (0, 16):
        raise Invalid("the id has the wrong size")
    r.varint(), r.string(), r.string()  # time, author, message


class File:
    def __init__(self, data):
        if data[: len(HEADER)] != HEADER:
            raise SystemExit("not a binc file, or an unsupported version")
        self.data = data
        self.problem = "none"
        wrong_checkpoint = None

        # Read as far as possible. `boundary` is the end of the last complete transaction.
        document = Document()
        position = len(HEADER)
        piece = 0  # where the hash starts (SP12)
        revision = transactions = missing = 0
        boundary = (position, piece, revision, transactions)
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
                elif operation == CHECKPOINT:
                    if missing:
                        raise Invalid("a checkpoint in a transaction")
                    if content.bytes(32) != blake3(data[piece:position]) and wrong_checkpoint is None:
                        wrong_checkpoint = (position, revision)
                    piece = position
                elif operation == SNAPSHOT:
                    if missing:
                        raise Invalid("a snapshot in a transaction")
                    read_info(content)
                else:
                    document.apply(operation, content)
            except (Invalid, Torn, UnicodeDecodeError):
                self.problem = f"invalid {revision}"
                break

            position = frame.position
            if missing:
                missing -= 1
            else:
                missing = count
                transactions += 1
            if not missing:
                boundary = (position, piece, revision, transactions)

        if missing and self.problem == "none":
            self.problem = "torn"
        self.length, piece, self.revision, self.transactions = boundary
        self.hash = blake3(data[piece : self.length])
        # Leave out the last transaction if it was not complete, or not valid
        is_whole = position == self.length and not self.problem.startswith("invalid")
        self.document = document if is_whole else self.replay()
        if wrong_checkpoint and wrong_checkpoint[0] < self.length:
            self.problem = f"checkpoint {wrong_checkpoint[1]}"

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
        for source, (document, name, address) in sorted(d.sources.items()):
            yield f"source {source} {uuid.UUID(bytes=document)} {quote(name)} {quote(address)}"
        to_print = [(0, "")]
        while to_print:
            node_id, indent = to_print.pop()
            node = self.document.nodes[node_id]
            type_id = f" type {node.type_id}" if node.type_id else ""
            name = f" name {quote(node.name)}" if node.name else ""
            yield f"{indent}node {node_id}{type_id}{name}"
            for attribute, (kind, value) in sorted(node.attributes.items()):
                yield f"{indent} set {attribute} {kind} {show(kind, value)}"
                unit, digits = node.units.get(attribute, ("", 0))
                if unit or digits:
                    yield f"{indent} unit {attribute} {quote(unit)}" + (f" {digits}" if digits else "")
            for tag in sorted(node.tags):
                yield f"{indent} tag {tag}"
            to_print += [(child, indent + " ") for child in reversed(node.children)]
        for _, comment in sorted(d.comments.items()):
            yield str(comment)


def describe(data):
    """The number of bytes, and the bytes or their hash"""
    if len(data) > 64:
        return f"{len(data)} sha256 {hashlib.sha256(data).hexdigest()}"
    return f"{len(data)} {data.hex()}" if data else "0"


def show(kind, value):
    return quote(value) if kind == "string" else str(value)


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
