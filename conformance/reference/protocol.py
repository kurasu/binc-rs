#!/usr/bin/env python3
"""Checks the recorded messages in vectors/protocol, without binc-rs.

    protocol.py <file.exchange>...

It decodes every message of the server as the protocol describes it, follows each open document from the
`Appended` messages with the hash after each one, and compares the result with the file that is stored.
"""

import sys

from binc import CHECKPOINT, SNAPSHOT, HEADER, TRANSACTION, File, Reader
from blake3 import blake3


def boolean(r):
    value = r.bytes(1)[0]
    assert value in (0, 1), "not a bool"
    return bool(value)


def varints(r):
    return [r.varint() for _ in range(r.varint())]


def strings(r):
    return [r.string() for _ in range(r.varint())]


def data(r):
    return r.bytes(r.varint())


def later(field):
    """A field that older versions don't send"""
    return lambda r: field(r) if r.position < len(r.data) else None


def optional(size):
    def read(r):
        value = data(r)
        assert len(value) in (0, size), "wrong size"
        return value

    return read


def entries(r):
    """Whether each is a directory, its name, and its details (SP15): (size, time) and (kind, id, type)"""
    names = [(boolean(r), r.string()) for _ in range(r.varint())]
    return with_details(r, names)


def with_details(r, names):
    """Also (revision, author, time) of the last change (SP26)"""
    details = later(number)(r) or 0
    files = [(r.varint(), r.varint()) if details & 1 else None for _ in names]
    kinds = [kind(r) if details & 2 else None for _ in names]
    last = [change(r) if details & 4 else None for _ in names]
    return [(*name, *more) for name, *more in zip(names, files, kinds, last)]


def change(r):
    revision = r.varint()
    return (revision, r.string(), r.varint()) if revision else (0,)


def changes(r):
    """What is gone, and what is there, as in a list"""
    names = [(boolean(r), boolean(r), r.string()) for _ in range(r.varint())]
    gone = [path for is_gone, _, path in names if is_gone]
    return gone, with_details(r, [name for is_gone, *name in names if not is_gone])


def kind(r):
    number = r.varint()
    return (number, uuid(r), r.string()) if number == 1 else (number,)


number, string, uuid, digest = Reader.varint, Reader.string, optional(16), optional(32)
CLIENT = {
    1: ("Connect", number, number, string, string, uuid, number),
    2: ("List", string, later(number)),
    3: ("Create", string, data),
    4: ("Open", string, uuid, number, digest),
    5: ("Submit", number, data, varints, later(number)),
    6: ("Close", number),
    7: ("Present", number, string, varints),
    8: ("Move", string, uuid, string),
    9: ("Delete", string, uuid),
    10: ("Follow", string, boolean, number),
    11: ("Unfollow", number),
}
SERVER = {
    65: ("Connected", number, string, number, varints, later(strings)),
    66: ("Listing", entries),
    67: ("Done",),
    68: ("Opened", number, uuid, number, number),
    69: ("Appended", number, number, digest, data),
    70: ("Accepted", number, boolean, string),
    71: ("Error", number, string, later(lambda r: r.bytes(len(r.data) - r.position))),
    72: ("Person", number, number, boolean, string, varints),
    73: ("Moved", number, string),
    74: ("Changed", number, changes),
    75: ("May", number, number),
}
CLOSING = {1, 2, 3, 4}


def decode(types, message):
    """Returns the name, the request id and the fields"""
    r = Reader(message)
    kind, request = r.varint(), r.varint()
    if kind not in types:
        return "unknown", request, []
    name, *fields = types[kind]
    return name, request, [field(r) for field in fields]


def split(operations):
    """Each operation as the bytes of its whole, and its number"""
    r = Reader(operations)
    while r.position < len(operations):
        start = r.position
        operation = r.varint(invert=0xFF)
        content = Reader(data(r))
        yield operation, operations[start : r.position], content


class Copy:
    """What a client has of a document"""

    def __init__(self, operations):
        self.operations = []
        self.piece = HEADER  # what the hash covers (SP12)
        self.append(b"".join(operations))

    def append(self, operations):
        for number, operation, _ in split(operations):
            self.operations.append(operation)
            if number == CHECKPOINT:
                self.piece = b""
            self.piece += operation

    def hash(self):
        return blake3(self.piece)


def transactions(operations):
    """The operations of each transaction, by its id"""
    result = {}
    for number, _, content in split(operations):
        if number == TRANSACTION:
            content.varint()
            current = result.setdefault(data(content), [])
        elif number == SNAPSHOT:
            result.setdefault(data(content), []).append(number)
        elif number != CHECKPOINT:
            current.append(number)
    return result


def move(files, old, new):
    """Give a file, or everything below a directory, another path, or remove it if that is empty"""
    for file in [f for f in files if f == old or f.startswith(old + "/")]:
        content = files.pop(file)
        if new:
            files[new + file[len(old) :]] = content


READ, WRITE, MANAGE = 1, 3, 4
WORDS = {"read": READ, "write": WRITE, "manage": MANAGE}
NOT_FOUND, NO_RIGHT = 6, 13


def right(files, path):
    """What everybody may do with a file (SP27), from the nearest document with rights. Nobody has logged in here."""
    name = path.rpartition("/")[2]
    while "/" in path:
        path = path.rpartition("/")[0]
        content = files.get(path + "/.rights.binc")
        if content is not None:
            document = File(content).replay()
            everybody = {i for i, name in document.types.items() if name == "everybody"}
            may = {i for i, name in document.attributes.items() if name == "may"}
            nodes = [document.nodes[i] for i in document.nodes[0].children]
            nodes = [n for n in nodes if n.type_id in everybody]
            highest = max((WORDS.get(str(v[1]), 0) for n in nodes for a, v in n.attributes.items() if a in may), default=0)
            # Who may not change the rights can still read them
            return READ if name == ".rights.binc" and highest == WRITE else highest
    return WRITE


def check_folder(folder, asked, *stored):
    """Whether somebody who follows a folder knows the same files as everybody else"""
    path, below, _ = asked
    prefix = path + "/" if path else ""
    files = {name: content for files in stored for name, content in files.items() if content is not None}
    expected = {name[len(prefix) :]: files[name] for name in files if name.startswith(prefix)}
    expected = {name: c for name, c in expected.items() if "/." not in "/" + name and (below or "/" not in name)}
    expected = {name: c for name, c in expected.items() if right(files, prefix + name) >= READ}
    assert {p for p, e in folder.items() if not e[0]} == set(expected), "a folder has other files"
    for name, content in expected.items():
        _, _, size, _, last = folder[name]
        assert size is None or size[0] == len(content), "another size"
        assert last is None or last[0] == len(list(split(content[8:]))), "another revision"


def check(path):
    before, after, copies, requests, last, documents = {}, {}, {}, {}, {}, {}
    submitted, appended, ended = {}, {}, set()
    present, people, folders, rights = {}, {}, {}, {}
    for line in open(path, encoding="utf-8"):
        words = line.split("#")[0].split()
        if not words:
            continue
        first, second, *rest = words
        content = bytes.fromhex("".join(rest))
        if first in ("file", "stored"):
            (before if first == "file" else after)[second] = content
        elif second == ">":
            assert first not in ended, "a message after the end"
            try:
                name, request, fields = decode(CLIENT, content)
            except Exception:
                name, request, fields = "malformed", 0, []
            requests[first, request] = name, fields
        elif second == "closed":
            assert last[first][0] == "Error" and last[first][2][0] in CLOSING, "closed without a reason"
            ended.add(first)
        else:
            name, request, fields = last[first] = decode(SERVER, content)
            asked = requests.get((first, request), ("", []))
            files = {**before, **documents}
            if name == "Opened":
                channel, _, start, current = fields
                file = asked[1][0]
                known = documents.get(file, before.get(file))
                stored = [o for _, o, _ in split(File(known).data[8 : File(known).length])]
                copy = copies[first, channel] = Copy(stored[:start])
                assert start in (0, asked[1][2]), "an unexpected start"
                assert start == 0 or copy.hash() == asked[1][3], "a start with another hash"
                assert current == len(stored), "wrong current revision"
                copy.file = file
            elif name == "May":
                channel, rights[first, channel] = fields
                file = copies[first, channel].file
                assert request == 0 and fields[1] == right(files, file), "another right"
            elif name == "Error" and fields[0] == NO_RIGHT:
                assert right(files, asked[1][0]) < WRITE, "this person may do that"
            elif name == "Error" and fields[0] == NOT_FOUND and asked[0] == "Open":
                # With an id, there can be another document
                assert asked[1][1] or asked[1][0] not in files or not right(files, asked[1][0]), "it is there"
            elif name == "Appended":
                channel, revision, expected, operations = fields
                assert rights[first, channel] >= READ, "nobody may read this"
                copy = copies[first, channel]
                assert copy.file, "a change of a document that is gone"
                copy.append(operations)
                assert len(copy.operations) == revision, "wrong revision"
                assert copy.hash() == expected, "wrong hash"
                documents[copy.file] = HEADER + b"".join(copy.operations)
                appended.update(transactions(operations))
            elif name == "Accepted":
                assert asked[0] == "Submit"
                sent = list(transactions(asked[1][1]).items())
                count, rejected, _ = fields
                assert rejected == (count < len(sent)), "nothing about some transactions"
                assert not count or rights[first, asked[1][0]] >= WRITE, "accepted from somebody who may only read"
                for i, (identity, operations) in enumerate(sent):
                    same = appended.get(identity) == operations
                    assert same == (i < count), "accepted, but not appended, or the other way round"
            elif name == "Person":
                channel, person, is_here, *presence = fields
                key = first, channel, person
                assert request == 0 and (is_here or key in people), "someone unknown left"
                if is_here:
                    people[key] = presence
                else:
                    del people[key]
            elif name == "Moved":
                channel, new = fields
                copy = copies[first, channel]
                # The server tells everybody before it answers, so the first one tells what happened to the file
                if copy.file in documents or copy.file in before:
                    documents.setdefault(copy.file, before.pop(copy.file, None))
                    move(documents, copy.file, new)
                copy.file = new
            elif name == "Listing":
                assert asked[0] in ("List", "Follow")
                if asked[0] == "Follow":
                    folders[first, request] = {entry[1]: entry for entry in fields[0]}
            elif name == "Changed":
                follow, (gone, there) = fields
                folder = folders[first, follow]
                for path in gone:
                    for other in [p for p in folder if not path or p == path or p.startswith(path + "/")]:
                        del folder[other]
                folder.update({entry[1]: entry for entry in there})
                check_folder(folder, requests[first, follow][1], before, documents)
            elif name == "Done":
                assert asked[0] in ("Create", "Close", "Present", "Move", "Delete", "Unfollow")
                if asked[0] == "Unfollow":
                    del folders[first, asked[1][0]]
                if asked[0] == "Move":
                    # If nobody has the file open
                    move(before, asked[1][0], asked[1][2])
                    move(documents, asked[1][0], asked[1][2])
                if asked[0] == "Delete" and asked[1][0].startswith(".trash"):
                    move(before, asked[1][0], "")
                    move(documents, asked[1][0], "")
                if asked[0] == "Present":
                    present[first, asked[1][0]] = asked[1][1:]
                if asked[0] == "Create":
                    documents[asked[1][0]] = HEADER + asked[1][1]
    for first, channel, _ in people:
        assert (first, channel) in present, "heard about others without telling anything"
    for file, content in after.items():
        assert content == documents.get(file, before.get(file)), "not what the clients have"
        if file in documents:
            assert File(content).problem == "none", "the stored file has a problem"
    assert set(before) | set(documents) == set(after), "other files are stored"


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    for path in sys.argv[1:]:
        try:
            check(path)
        except Exception as e:
            raise SystemExit(f"{path}: {type(e).__name__}: {e}")
    print(f"{len(sys.argv) - 1} passed")


if __name__ == "__main__":
    main()
