# SP7: Document type

Status: **accepted** 2026-12-22, part of the [draft of v1.1](binc-v1.1.md). Format change: one conventional attribute.

## Problem

A binc file doesn't tell what is in it. An application can't refuse a file of another application before showing
nonsense, and a generic tool can't tell the user what a document is.

## Proposal

A string attribute on the root node named `binc.type`, holding a URI that names the kind of document. It works like
`binc.id` (SP4), and needs nothing beyond v1.

```
binc.type = "https://example.com/notes"
```

- **The URI is only a name.** Programs compare it as text, byte for byte, and never load it. Something useful
  can be there, such as a description for people. Whoever defines a type uses a domain they own, or a `urn:uuid:`.
- **It is optional.** Without it, the kind of document is unknown. An application may still open such a file.
- **It is set when the document is created**, and rarely changes.
- **An application** should not edit a document with a type it doesn't know, unless the user asks it to. **Changed** by the spec owner on 2026-12-23: it may change nodes of
  types that it knows, in every document, as the [conventions](../conventions.md#which-documents-an-application-may-edit) describe.
- **Generic tools** show it, and otherwise ignore it. They must be able to open every type.
- **Versions** of a type are up to whoever defines it. A change that older versions of the application can't work with
  should have a new URI.

## Not proposed: a schema

A language that describes which nodes, attributes and types a document can have. It would let tools check documents and
offer better editors. But it is as large as the rest of the format, and nobody needs it yet. The type is where such a
description could be found later, so nothing is lost by waiting.

## Compatibility

v1 readers see an ordinary attribute. Names starting with `binc.` are already reserved by SP4.

## In binc-rs

`View::document_type` reads it, the explorer shows it for the root node, and `binc check` prints it. Applications set it in new
documents, and can warn when a document has another type.

## Decisions

1. **The attribute `binc.type` with a URI.** Accepted.
2. **No schema language for now.** Accepted.
