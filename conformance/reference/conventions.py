#!/usr/bin/env python3
"""Finds the tasks and people in a document, as docs/conventions describes them:

    conventions.py show <file>        print them as JSON
    conventions.py check <file>...    compare them with the .json files next to the documents

It uses the reader in binc.py, and was written from the text, not from the program that makes the example files.
"""

import json
import re
import sys
import uuid
from datetime import datetime, timedelta
from pathlib import Path
from urllib.parse import unquote as decode

from binc import File

MOMENT, CLOCK, DAY, YEARLY = 1, 2, 3, 4  # SP16
FORMATS = {1: "PNG", 2: "JPEG", 3: "GIF", 4: "WebP"}  # SP10


def unquote(text):
    """The opposite of `quote` in binc.py"""
    return re.sub(r"\\(x..|.)", lambda m: chr(int(m[1][1:], 16)) if len(m[1]) > 1 else m[1], text[1:-1])


def time_text(kind, value, zone):
    """The text in SP16"""
    if kind in (DAY, YEARLY):
        day = datetime(1970, 1, 1) + timedelta(days=value)
        return f"{day:%Y-%m-%d}" if kind == DAY else f"--{day:%m-%d}"
    time = datetime(1970, 1, 1) + timedelta(milliseconds=value)
    end = "Z" if kind == MOMENT else f"[{zone}]" if zone else ""
    return time.isoformat() + end


class Conventions:
    def __init__(self, path):
        self.path = path
        self.document = File(path.read_bytes()).document
        self.names = {name: i for i, name in self.document.attributes.items()}

    def type(self, node):
        return self.document.types.get(node.type_id)

    def value(self, node, name, kind):
        """The text of an attribute. One of another kind is unknown, so it is as if it was missing."""
        found, value = node.attributes.get(self.names.get(name), (None, None))
        return value if found == kind else None

    def string(self, node, name):
        value = self.value(node, name, "string")
        return None if value is None else unquote(value)

    def time(self, node, name, *kinds):
        value = self.value(node, name, "time")
        if value is None:
            return None
        kind, number, *zone = value.split(" ", 2)
        return time_text(int(kind), int(number), unquote(zone[0]) if zone else "") if int(kind) in kinds else None

    def reference(self, node, name):
        value = self.value(node, name, "reference")
        if value is None:
            return None
        source, target, *old = value.split(" ", 2)
        source, target = int(source), int(target)
        result = {"name": unquote(old[0]) if old else ""}
        document, address = self.source(source) if source else (self.document, None)
        if document and target in document.nodes:
            result = {"name": document.nodes[target].name, "node": target}
            if address:
                result["document"] = address
        return result

    def source(self, source):
        """Another document, if it can be read and is the right one (SP17). Only files in the same folder."""
        expected, _, address = self.document.sources[source]
        path = self.path.parent / decode(address)
        if "/" in address or not path.exists():
            return None, None
        other = Conventions(path)
        found = other.string(other.document.nodes[0], "binc.id")
        is_same = found is not None and uuid.UUID(found).bytes == expected
        return (other.document, address) if is_same else (None, None)

    def children(self, node, kind):
        children = (self.document.nodes[c] for c in node.children)
        return [c for c in children if self.type(c) == kind]

    def person(self, node_id, node):
        photo = self.value(node, "photo", "image")
        if photo:
            image_format, size = map(int, photo.split(" ")[:2])
            photo = {"format": FORMATS.get(image_format, "unknown"), "bytes": size}
        return clean(
            node=node_id,
            name=node.name,
            uid=self.string(node, "uid"),
            text=self.string(node, "text"),
            organization=self.string(node, "organization"),
            birthday=self.time(node, "birthday", DAY, YEARLY),
            photo=photo,
            contacts=[
                clean(**{name: self.string(c, name) for name in ("kind", "value", "label")})
                for c in self.children(node, "binc.contact")
            ],
            tags=self.tags(node),
        )

    def task(self, node_id, node):
        status = self.string(node, "status") or "needs-action"
        return clean(
            node=node_id,
            name=node.name,
            status=status,
            completed=self.time(node, "completed", MOMENT) if status == "completed" else None,
            uid=self.string(node, "uid"),
            text=self.string(node, "text"),
            start=self.time(node, "start", CLOCK, DAY),
            due=self.time(node, "due", CLOCK, DAY),
            assignee=self.reference(node, "assignee"),
            participants=[
                clean(name=p.name, person=self.reference(p, "person"), reply=self.string(p, "reply"))
                for p in self.children(node, "binc.participant")
            ],
            tags=self.tags(node),
        )

    def tags(self, node):
        return sorted(self.document.tags[t] for t in node.tags)

    def find(self):
        """Everything, wherever it is. Tasks go into the nearest one above them."""
        result = {"people": [], "tasks": []}
        waiting = [(0, result)]
        while waiting:
            node_id, above = waiting.pop()
            node = self.document.nodes[node_id]
            if self.type(node) == "binc.person":
                result["people"].append(self.person(node_id, node))
            elif self.type(node) == "binc.task":
                task = self.task(node_id, node)
                above.setdefault("tasks", []).append(task)
                above = task
            waiting += [(child, above) for child in reversed(node.children)]
        return result


def clean(**fields):
    """Leave out what is missing"""
    return {name: value for name, value in fields.items() if value is not None and value != []}


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ("show", "check"):
        raise SystemExit(__doc__)
    failed = 0
    for path in map(Path, sys.argv[2:]):
        found = Conventions(path).find()
        if sys.argv[1] == "show":
            print(json.dumps(found, indent=2, ensure_ascii=False))
        elif found == json.loads(path.with_suffix(".json").read_text("utf-8")):
            print(f"{path}: ok")
        else:
            failed += 1
            print(f"{path}: FAILED, found {json.dumps(found, indent=2, ensure_ascii=False)}")
    raise SystemExit(failed > 0)


if __name__ == "__main__":
    main()
