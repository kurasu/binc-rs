#!/usr/bin/env python3
"""Finds the people, tasks, events and everything else in a document that docs/conventions describes:

    conventions.py show <file>        print them as JSON
    conventions.py check <file>...    compare them with the .json files next to the documents

It uses the reader in binc.py, and was written from the text, not from the program that makes the example files.
"""

import json
import math
import re
import struct
import sys
import uuid
from datetime import datetime, timedelta, timezone
from itertools import islice, takewhile
from pathlib import Path
from urllib.parse import unquote as decode

from binc import ELEMENTS, FLOATS, INTEGERS, File
from repeating import Rule, UnknownRule, moment, zone_named

MOMENT, CLOCK, DAY, YEARLY, LENGTH, DAYS = 1, 2, 3, 4, 5, 6  # SP16
EPOCH = datetime(1970, 1, 1)
VIEWER = "Europe/Berlin"  # The time zone of whoever is reminded
INTEGER_TYPES = {name for name, _, _ in INTEGERS.values()}
FLOAT_TYPES = {name for name, _ in FLOATS.values()}
# The units that are times and always as long: seconds with a prefix, and others (UCUM)
TIME_UNIT = r"(Y|Z|E|P|T|G|M|k|h|da|d|c|m|u|n|p|f|a|z|y)?s|min|h|d|wk"
FORMATS = {1: "PNG", 2: "JPEG", 3: "GIF", 4: "WebP"}  # SP10


def unquote(text):
    """The opposite of `quote` in binc.py"""
    return re.sub(r"\\(x..|.)", lambda m: chr(int(m[1][1:], 16)) if len(m[1]) > 1 else m[1], text[1:-1])


def time_text(kind, value, zone):
    """The text in SP16"""
    if kind in (DAYS, LENGTH) and value < 0:
        return "-" + time_text(kind, -value, zone)
    if kind == DAYS:
        return f"P{value}D"
    if kind == LENGTH:
        if value == 0:
            return "PT0S"
        seconds, ms = divmod(value, 1000)
        parts = ((seconds // 3600, "H"), (seconds // 60 % 60, "M"), (seconds % 60, "S"))
        if ms:
            raise NotImplementedError("parts of a second")
        return "PT" + "".join(f"{n}{unit}" for n, unit in parts if n)
    if kind in (DAY, YEARLY):
        day = EPOCH + timedelta(days=value)
        return f"{day:%Y-%m-%d}" if kind == DAY else f"--{day:%m-%d}"
    time = EPOCH + timedelta(milliseconds=value)
    end = "Z" if kind == MOMENT else f"[{zone}]" if zone else ""
    return time.isoformat() + end


def planned(time):
    """A day or a time on the clock as a datetime"""
    kind, value, _ = time
    return EPOCH + (timedelta(days=value) if kind == DAY else timedelta(milliseconds=value))


def planned_text(kind, time, zone):
    unit = timedelta(days=1) if kind == DAY else timedelta(milliseconds=1)
    return time_text(kind, (time - EPOCH) // unit, zone)


def is_position(text):
    """Whether it is somewhere on the earth, as in RFC 5870"""
    number = r"(-?[0-9]+(?:\.[0-9]+)?)"
    found = re.fullmatch(rf"geo:{number},{number}(?:,{number})?((?:;[^;]*)*)", text or "", re.IGNORECASE | re.DOTALL)
    if not found or abs(float(found[1])) > 90 or abs(float(found[2])) > 180:
        return False
    others = [part.partition("=") for part in found[4].lower().split(";")]
    return all(value == "wgs84" for name, _, value in others if name == "crs")


def scaled(number, digits):
    """A whole number of which so many digits are behind the point"""
    return number / 10**digits if digits else number


def elements(array):
    """Some elements of an array as numbers, and NaN as None"""
    kind, size = ELEMENTS[array.element]
    parts = (array.elements[i : i + size] for i in range(0, len(array.elements), size))
    if kind in ("f16", "f32", "f64"):
        numbers = (struct.unpack({2: ">e", 4: ">f", 8: ">d"}[size], part)[0] for part in parts)
        return (None if math.isnan(n) else n for n in numbers)
    return (int.from_bytes(part, "big", signed=kind.startswith("i")) for part in parts)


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
        return self.value(node, name, "string")

    def raw_time(self, node, name, *kinds):
        """The kind, the number and the zone"""
        value = self.value(node, name, "time")
        if value is None:
            return None
        kind, number, *zone = value.split(" ", 2)
        return (int(kind), int(number), unquote(zone[0]) if zone else "") if int(kind) in kinds else None

    def time(self, node, name, *kinds):
        value = self.raw_time(node, name, *kinds)
        return value and time_text(*value)

    def number(self, node, name):
        """A number and its unit (SP21)"""
        kind, value = node.attributes.get(self.names.get(name), (None, None))
        if kind in INTEGER_TYPES:
            return scaled(int(value), self.digits(node, name)), self.unit(node, name)
        if kind in FLOAT_TYPES:
            return struct.unpack(">f" if kind == "f32" else ">d", bytes.fromhex(value))[0], self.unit(node, name)
        return None

    def unit(self, node, name):
        return node.units.get(self.names.get(name), ("", 0))[0] or None

    def digits(self, node, name):
        """How many digits of a whole number are behind the point (SP24)"""
        return node.units.get(self.names.get(name), ("", 0))[1]

    def numbers(self, node, name, array):
        """The elements of an array. Digits mean nothing for floats."""
        is_whole = ELEMENTS[array.element][0] in INTEGER_TYPES
        digits = self.digits(node, name) if is_whole else 0
        return (scaled(n, digits) for n in elements(array))

    def reference(self, node, name):
        value = self.value(node, name, "reference")
        if value is None:
            return None
        source, target, *old = value.split(" ", 2)
        source, target = int(source), int(target)
        result = {"name": unquote(old[0]) if old else ""}
        other, address = self.source(source) if source else (self, None)
        if other and target in other.document.nodes:
            result = {"name": other.document.nodes[target].name, "node": target}
            if address:
                result["document"] = address
        return result

    def next_to_text(self, node, text, reference):
        """A text, and a reference to the same thing if that counts: if it has the same name, or if there is no text"""
        text = self.string(node, text)
        value = self.value(node, reference, "reference")
        if value is None or text == "":
            return text, None
        name = value.split(" ", 2)[2:]
        is_same = text is None or text == (unquote(name[0]) if name else "")
        return text, self.reference(node, reference) if is_same else None

    def belongs_to(self, node_id, node):
        """What something is about, as a document and the id there: a reference, or what it is directly in"""
        value = self.value(node, "about", "reference")
        if value is None:
            return self, node.parent
        source, target = map(int, value.split(" ", 2)[:2])
        other = self.source(source)[0] if source else self
        return (other, target) if other and target in other.document.nodes else None

    def about(self, node_id, node):
        """The same to show. Folders and nodes without a type only group."""
        if self.value(node, "about", "reference") is not None:
            return self.reference(node, "about")
        parent = self.document.nodes[node.parent]
        if node.parent == 0 or self.type(parent) in (None, "binc.folder"):
            return None
        return {"name": parent.name, "node": node.parent}

    def source(self, source):
        """Another document, if it can be read and is the right one (SP17). Only files in the same folder."""
        expected, _, address = self.document.sources[source]
        path = self.path.parent / decode(address)
        if "/" in address or not path.exists():
            return None, None
        other = Conventions(path)
        found = other.value(other.document.nodes[0], "binc.id", "uuid")
        is_same = found is not None and uuid.UUID(found).bytes == expected
        return (other, address) if is_same else (None, None)

    def children(self, node, kind):
        children = (self.document.nodes[c] for c in node.children)
        return [c for c in children if self.type(c) == kind]

    def image(self, node, name):
        image = self.value(node, name, "image")
        if image is None:
            return None
        image_format, size = map(int, image.split(" ")[:2])
        return {"format": FORMATS.get(image_format, "unknown"), "bytes": size}

    def links(self, node):
        """The ids of the bookmarks directly in something else, without those that are about another thing"""
        nodes = self.document.nodes
        children = [c for c in node.children if self.type(nodes[c]) == "binc.bookmark"]
        return [c for c in children if self.value(nodes[c], "about", "reference") is None]

    def bookmark(self, node_id, node):
        return clean(
            node=node_id,
            name=node.name,
            url=self.string(node, "url"),
            uid=self.string(node, "uid"),
            text=self.string(node, "text"),
            added=self.time(node, "added", MOMENT),
            icon=self.image(node, "icon"),
            about=self.reference(node, "about"),
            tags=self.tags(node),
        )

    def folder(self, node_id, node):
        text = self.string(node, "text")
        return clean(node=node_id, name=node.name, text=text, tags=self.tags(node))

    def contacts(self, node):
        fields = ("kind", "value", "label")
        return [clean(**{f: self.string(c, f) for f in fields}) for c in self.children(node, "binc.contact")]

    def common(self, node_id, node):
        """What most types have"""
        return dict(
            node=node_id,
            name=node.name,
            uid=self.string(node, "uid"),
            text=self.string(node, "text"),
            added=self.time(node, "added", MOMENT),
            links=self.links(node),
            tags=self.tags(node),
        )

    def organization(self, node_id, node):
        logo, contacts = self.image(node, "logo"), self.contacts(node)
        return clean(**self.common(node_id, node), logo=logo, contacts=contacts)

    def place(self, node_id, node, around):
        """It has the address and the position of the place around it if it has none itself"""
        address, position = self.string(node, "address"), self.string(node, "position")
        return clean(
            **self.common(node_id, node),
            address=around.get("address") if address is None else address,
            position=position if is_position(position) else around.get("position"),
            contacts=self.contacts(node),
        )

    def recipe(self, node_id, node):
        def length(name):
            found = self.raw_time(node, name, LENGTH, DAYS)
            return time_text(*found) if found and found[1] > 0 else None

        lengths = {name: length(name) for name in ("prep-time", "cook-time", "total-time")}
        serves, photo = self.string(node, "yield"), self.image(node, "photo")
        return clean(**self.common(node_id, node), **{"yield": serves}, **lengths, photo=photo)

    def ingredient(self, node_id, node):
        amount, text = self.string(node, "amount"), self.string(node, "text")
        return clean(node=node_id, name=node.name, amount=amount, text=text)

    def step(self, node_id, node):
        text, photo = self.string(node, "text"), self.image(node, "photo")
        return clean(node=node_id, name=node.name or None, text=text, photo=photo)

    def file(self, node_id, node):
        data, media_type = self.value(node, "data", "binary"), self.string(node, "media-type")
        contents = {"bytes": int(data.split(" ")[0])} if data else self.image(node, "data")
        about = self.about(node_id, node)
        return clean(**self.common(node_id, node), **{"media-type": media_type}, data=contents, about=about)

    def reminder(self, node_id, node):
        at = self.raw_time(node, "at", MOMENT, CLOCK, LENGTH, DAYS)
        return clean(
            node=node_id,
            name=node.name or None,
            at=at and time_text(*at),
            **{"relative-to": self.string(node, "relative-to")},
            about=self.about(node_id, node),
            times=[t.replace(tzinfo=None).isoformat() + "Z" for t in islice(self.reminds_at(node_id, node, at), 10)],
        )

    def reminds_at(self, node_id, node, at):
        """The moments in UTC, for somebody with the clock of `VIEWER`. There can be no end."""
        other, target = self.belongs_to(node_id, node) or (None, None)
        if at is None or other is None:
            return
        thing, viewer = other.document.nodes[target], zone_named(VIEWER)
        # Each one with its start and its end, as the time, the zone and the moment if that is known
        if other.type(thing) == "binc.task":
            if other.string(thing, "status") in ("completed", "cancelled"):
                return
            due, start = (other.raw_time(thing, name, CLOCK, DAY) for name in ("due", "start"))
            due, start = (t and (planned(t), t[2], None) for t in (due, start))
            sides = [{None: due, "end": due, "start": start}]
        elif other.type(thing) in ("binc.event", "binc.event.change"):
            is_change = other.type(thing) == "binc.event.change"
            event = other.document.nodes[thing.parent] if is_change else thing
            if is_change and other.type(event) != "binc.event":
                return
            if at[0] in (MOMENT, CLOCK) and not is_change:
                sides = [{}] if other.string(event, "status") != "cancelled" else []
            else:
                start = other.raw_time(event, "start", CLOCK, DAY)
                found = other.times(event, start, thing if is_change else None) if start else []
                is_on = lambda time: (time.get("status") or other.string(event, "status")) != "cancelled"
                sides = ({None: start, "start": start, "end": end} for time, start, end in found if is_on(time))
        else:
            return

        kind, number, zone = at
        if kind in (MOMENT, CLOCK):
            # Only once, if there is anything that it can be for
            for _ in islice(sides, 1):
                utc = timezone.utc if kind == MOMENT else zone_named(zone) or viewer
                yield moment(planned(at), utc)
            return
        side = self.string(node, "relative-to")
        if side is None and self.names.get("relative-to") in node.attributes:
            return
        for one in sides:
            if one.get(side):
                time, zone, in_utc = one[side]
                tz = zone_named(zone) or viewer
                if kind == DAYS:
                    yield moment(time + timedelta(days=number), tz)
                else:
                    yield (in_utc or moment(time, tz)) + timedelta(milliseconds=number)

    def array(self, node_id, node):
        values, missing = self.value(node, "values", "array"), self.number(node, "missing")
        axes = []
        if values:
            first = [None if missing and n == missing[0] else n for n in islice(self.numbers(node, "values", values), 10)]
            shown = {"type": ELEMENTS[values.element][0], "size": values.sizes, "first": first}
            unit = self.unit(node, "values")
            shown.update({"unit": unit} if unit else {})
            # Those of the array itself, and then those of the arrays around it
            nodes = {}
            around = node
            while self.type(around) == "binc.array":
                for axis in self.children(around, "binc.array.axis"):
                    dimension = self.number(axis, "dimension")
                    if dimension:
                        nodes.setdefault(dimension[0], axis)
                around = self.document.nodes[around.parent]
            axes = [self.axis(nodes.get(i), size) for i, size in enumerate(values.sizes)]
        return clean(**self.common(node_id, node), values=shown if values else None, axes=axes)

    def axis(self, node, size):
        """The first positions of a dimension, and what they mean"""
        plain = {"positions": list(range(min(size, 10)))}
        if node is None:
            return plain
        plain["name"] = node.name
        labels = [label.name for label in self.children(node, "binc.array.label")]
        values, unit = self.value(node, "values", "array"), None
        has = lambda name: self.names.get(name) in node.attributes
        if has("values"):
            if not values or values.sizes != [size]:
                return plain
            distances, unit = list(islice(self.numbers(node, "values", values), 10)), self.unit(node, "values")
        else:
            step = self.number(node, "step") if has("step") else (1, None)
            if step is None or step[0] == 0 or not math.isfinite(step[0]):
                return plain
            distances, unit = [i * step[0] for i in range(min(size, 10))], step[1]
        if labels and len(labels) != size:
            return plain
        start, begin = self.number(node, "start"), self.time(node, "start", MOMENT)
        if begin:
            if not re.fullmatch(TIME_UNIT, unit or ""):
                return plain
        elif has("start"):
            if start is None or start[1] != unit:
                return plain
            distances = [None if d is None else d + start[0] for d in distances]
        return clean(name=node.name, start=begin, unit=unit, labels=labels[:10], positions=distances)

    def person(self, node_id, node):
        organization, member_of = self.next_to_text(node, "organization", "member-of")
        return clean(
            node=node_id,
            name=node.name,
            uid=self.string(node, "uid"),
            text=self.string(node, "text"),
            organization=organization,
            **{"member-of": member_of},
            added=self.time(node, "added", MOMENT),
            birthday=self.time(node, "birthday", DAY, YEARLY),
            photo=self.image(node, "photo"),
            contacts=self.contacts(node),
            links=self.links(node),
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
            participants=self.participants(node),
            links=self.links(node),
            tags=self.tags(node),
        )

    def participants(self, node, *changes):
        """Those in a task or an event. One in a change of it replaces the same person."""

        def who(p):
            person = self.value(p, "person", "reference")
            return person.split(" ", 2)[:2] if person else p.name

        def show(p):
            return clean(name=p.name, person=self.reference(p, "person"), reply=self.string(p, "reply"))

        found = [(who(p), show(p)) for p in self.children(node, "binc.participant")]
        for change in changes:
            for p in self.children(change, "binc.participant"):
                same = next((i for i, (other, _) in enumerate(found) if other == who(p)), len(found))
                found[same : same + 1] = [(who(p), show(p))]
        return [participant for _, participant in found]

    def duration(self, node, start):
        """What fits to the start: only days for a day, and more than nothing"""
        kinds = (DAYS,) if start[0] == DAY else (DAYS, LENGTH)
        found = self.raw_time(node, "duration", *kinds)
        return found if found and found[1] > 0 else None

    def event(self, node_id, node):
        start = self.raw_time(node, "start", CLOCK, DAY)
        duration = start and self.duration(node, start)
        location, place = self.next_to_text(node, "location", "place")
        return clean(
            node=node_id,
            name=node.name,
            status=self.string(node, "status") or "confirmed",
            uid=self.string(node, "uid"),
            text=self.string(node, "text"),
            start=start and time_text(*start),
            duration=duration and time_text(*duration),
            location=location,
            place=place,
            repeat=self.string(node, "repeat"),
            participants=self.participants(node),
            links=self.links(node),
            tags=self.tags(node),
            times=start and [time for time, *_ in islice(self.times(node, start), 10)],
        )

    def times(self, node, start, only=None):
        """When it takes place, or only the time of one change. Each is as in the results, and then the start and the end, as
        the time, the zone and the moment. There can be no end."""
        kind, _, zone = start
        changes = {}
        for change in self.children(node, "binc.event.change"):
            of = self.raw_time(change, "of", kind)
            if of:
                changes.setdefault(planned(of), []).append(change)
        if only:
            for of in (of for of, all_here in changes.items() if any(c is only for c in all_here)):
                yield from self.one_time(node, start, of, changes[of])
            return
        try:
            times = Rule(self.string(node, "repeat") or "", planned(start), kind == DAY, zone).times()
        except UnknownRule:
            times = iter([planned(start)])
        # Those of the rule, and in between those that only have a change
        extra = sorted(changes)
        for time in times:
            for of in takewhile(lambda of: of < time, list(extra)):
                extra.remove(of)
                yield from self.one_time(node, start, of, changes[of])
            if time in extra:
                extra.remove(time)
            yield from self.one_time(node, start, time, changes.get(time, []))
        for of in extra:
            yield from self.one_time(node, start, of, changes[of])

    def one_time(self, node, start, of, changes):
        def last(find):
            return next((value for c in reversed(changes) if (value := find(c)) is not None), None)

        if last(lambda c: self.string(c, "status") or None) == "cancelled":
            return
        moved = last(lambda c: self.raw_time(c, "start", CLOCK, DAY))
        kind, _, zone = moved or start
        time = planned(moved) if moved else of
        duration = last(lambda c: self.duration(c, (kind,))) or self.duration(node, (kind,))
        when, end, in_utc, end_in_utc, tz = time, None, None, None, zone_named(zone)
        if tz:
            in_utc = moment(time, tz)
            when = in_utc.astimezone(tz).replace(tzinfo=None, fold=0)
        if duration and duration[0] == DAYS:
            end = time + timedelta(days=duration[1])
            end_in_utc = moment(end, tz) if tz else None
        elif duration:
            end = time + timedelta(milliseconds=duration[1])
            end_in_utc = in_utc + timedelta(milliseconds=duration[1]) if tz else None
        elif kind == DAY:
            end = time + timedelta(1)
        if end_in_utc:
            end = end_in_utc.astimezone(tz).replace(tzinfo=None, fold=0)
        # A text and a place belong together, so both are from the same change
        where = lambda c: next((w for w in [self.next_to_text(c, "location", "place")] if w != (None, None)), None)
        location, place = last(where) or (None, None)
        result = clean(
            of=planned_text(start[0], of, start[2]),
            start=planned_text(kind, when, zone),
            last=planned_text(DAY, end - timedelta(1), "") if kind == DAY else None,
            end=planned_text(kind, end, zone) if end and kind == CLOCK else None,
            moment=in_utc and in_utc.replace(tzinfo=None).isoformat() + "Z",
            name=last(lambda c: c.name or None),
            status=last(lambda c: self.string(c, "status") or None),
            location=location,
            place=place,
            text=last(lambda c: self.string(c, "text")),
            participants=people if (people := self.participants(node, *changes)) != self.participants(node) else None,
        )
        if result["of"] == result["start"]:
            del result["of"]
        yield result, (when, zone, in_utc), end and (end, zone, end_in_utc)

    def tags(self, node):
        return sorted(self.document.tags[t] for t in node.tags)

    def find(self):
        """Everything, wherever it is. Some types go into the nearest one above them."""
        result = {"people": [], "tasks": [], "events": [], "bookmarks": [], "folders": []}
        # Where each type goes: the nearest one above, and the field there. Without one, it is a part of nothing.
        top = {
            "binc.person": (result, "people"),
            "binc.task": (result, "tasks"),
            "binc.event": (result, "events"),
            "binc.bookmark": (result, "bookmarks"),
            "binc.folder": (result, "folders"),
            "binc.organization": (result, "organizations"),
            "binc.place": (result, "places"),
            "binc.recipe": (result, "recipes"),
            "binc.file": (result, "files"),
            "binc.reminder": (result, "reminders"),
            "binc.array": (result, "arrays"),
        }
        waiting = [(0, top)]
        while waiting:
            node_id, above = waiting.pop()
            node = self.document.nodes[node_id]
            kind = self.type(node)
            if kind != "binc.array" and node_id != 0:
                # Only those directly in another one are its parts
                above = {**above, "binc.array": (result, "arrays")}
            if kind in above:
                around, field = above[kind]
                if kind == "binc.recipe.part":
                    found = {"node": node_id, "name": node.name}
                elif kind == "binc.place":
                    found = self.place(node_id, node, around)
                else:
                    found = getattr(self, kind.removeprefix("binc."))(node_id, node)
                around.setdefault(field, []).append(found)
                if kind == "binc.task":
                    above = {**above, kind: (found, "tasks")}
                elif kind in ("binc.organization", "binc.place", "binc.array"):
                    above = {**above, kind: (found, "parts")}
                elif kind in ("binc.recipe", "binc.recipe.part"):
                    parts = {"ingredient": "ingredients", "step": "steps", "recipe.part": "parts"}
                    above = {**above, **{f"binc.{part}": (found, field) for part, field in parts.items()}}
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
