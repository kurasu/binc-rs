# `binc.organization`

Status: **draft** of 2026-12-27, to be decided. No program has it yet.

A company, a school, a club, an office of the city: a single thing that acts, but not a person. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | vCard |
|---|---|---|
| Name of the node | What it is called | `FN`, with `KIND:org` |
| `logo` | Image, [in the document](../spec-proposals/sp10-binary-and-arrays.md), as small as it is shown | `LOGO` |
| Nodes of type [`binc.contact`](person.md#binccontact) directly in it | How to reach it | `EMAIL`, `TEL`, `ADR`, `URL` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links | |
| Nodes of type `binc.organization` in it | Parts of it, such as departments | The second and later parts of `ORG` |

- **All fields are optional.**
- **It is a type of its own,** and not a person with a `kind` as in [vCard](https://www.rfc-editor.org/rfc/rfc6350.html#section-6.1.4), because here the type of a node says what it is. It has no birthday, and nobody has to guess.
- **People aren't put into it** to say that they belong to it. A person has one place in the tree, which is the one that somebody has chosen, and can belong to several organizations.
- **It is not a group.** All of its fields are about the whole, and it has no list of members, which vCard forbids for the same reason. [Groups of people](../conventions-ideas.md#14-groups-of-people) are for later.

```
Example Events  binc.organization  logo=PNG, 900 bytes
  binc.contact  kind=email  value=office@example.com
  binc.contact  kind=address  value=1 Example Street\nExampletown
  Accounting  binc.organization
    binc.contact  kind=email  value=invoices@example.com
Walter Sobchak  binc.person  organization=Accounting  member-of=→ Accounting
Nora Lind  binc.person  organization=Another Company
```

## In a person

| New field of [`binc.person`](person.md) | Value |
|---|---|
| `member-of` | Reference to the organization, next to `organization`, by the [rule for both](about.md#a-reference-next-to-a-text) |

`organization` stays a text, so everything from before is still right, and programs that don't know `member-of` show the same as today. schema.org has [`memberOf`](https://schema.org/memberOf) with this meaning, for jobs and for clubs.

A program that shows an organization can list the people who are a `member-of` it, in the documents that it has open.

## Importing an address book

- A card with `KIND:org` is an organization, and one without `KIND` is a person, as vCard says.
- **Many cards come without `KIND`,** because it is only in version 4. If the name of a card is the same as its `ORG`, it is probably an organization. The program asks, or shows a list to choose from. It doesn't guess silently.
- **A `binc.person` that is really a company** can get the other type. The node keeps its id, so all references to it stay right. `photo` becomes `logo`, and what doesn't fit stays in the document.
- `ORG` can have parts, such as a company and a department. `organization` gets them as one text. An import doesn't make organizations of them by itself, or an address book of 500 people gets 200 that nobody wanted.

## Not in it

| | Why |
|---|---|
| Job title and role of a person | Fields of the person, for later. They belong to one membership, so somebody with two needs a node for each. |
| Several organizations for one person | The same. Until then, there is only the first one. |
| As the `assignee` of a task, or taking part in an event | Those are [references to a person](person.md#references-to-people). A program would not expect anything else. |
| Tax numbers, bank accounts | For a convention about invoices, if there is ever one |
| Who owns whom | Parts are enough |

## What it needs

Nothing in the format. In programs: the explorer would have a form for it, and the one for a person would offer the organizations of the document.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Is it a type of its own? | **Yes.** `kind` in `binc.person` would be read wrongly by programs that don't know it: they would show a company as somebody. |
| 2 | Does a person get `member-of` next to `organization`? | **Yes** |
| 3 | Are organizations in an organization its parts? | **Yes,** as rooms in a [place](place.md) |

## Changes

- 2026-12-27: The first draft
