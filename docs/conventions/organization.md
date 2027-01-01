# `binc.organization`

A company, a school, a club, an office of the city: a single thing that acts, but not a person. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | vCard |
|---|---|---|
| Name of the node | What it is called | `FN`, with `KIND:org` |
| `text`, `added`, tags | As everywhere | `NOTE`, `CREATED`, `CATEGORIES` |
| `logo` | Image, [in the document](../spec-proposals/sp10-binary-and-arrays.md), as small as it is shown | `LOGO` |
| Nodes of type [`binc.contact`](person.md#binccontact) directly in it | How to reach it | `EMAIL`, `TEL`, `ADR`, `URL` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links | |
| Nodes of type `binc.organization` in it, at any depth | Parts of it, such as departments | The second and later parts of `ORG` |

- **All fields are optional.**
- **It is a type of its own,** and not a person with a `kind` as in [vCard](https://www.rfc-editor.org/rfc/rfc6350.html#section-6.1.4), because here the type of a node says what it is. It has no birthday, and nobody has to guess.
- **People aren't put into it** to say that they belong to it. A person has one place in the tree, which is the one that somebody has chosen, and can belong to several organizations.
- **It is not a group.** All of its fields are about the whole, and it has no list of members, which vCard forbids for the same reason. [Groups of people](../conventions-ideas.md#14-groups-of-people) are for later.

- **It is a part of the nearest one above it,** also if there are other nodes between them, as for [tasks](task.md).

## In a person

| New field of [`binc.person`](person.md) | Value |
|---|---|
| `member-of` | Reference to the organization, next to `organization`, by the [rule for both](about.md#a-reference-next-to-a-text) |

`organization` stays a text, so everything from before is still right, and programs that don't know `member-of` show the same as today. schema.org has [`memberOf`](https://schema.org/memberOf) with this meaning, for jobs and for clubs.

- **Only the text counts** if somebody has changed it later, and an empty one means that there is none.
- **Programs in Rust** can use `MEMBER_OF` in the crate `binc-conventions`, which reads and writes both.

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

## Examples

[`organizations.binc`](examples/organizations.binc) and [what is in it](examples/organizations.json). Some things are easy to get wrong:

- "Kitchen" is a part of "Example Events", although it is in the folder "Others".
- Tom Reed has a text that somebody has changed without the reference, so only "Garden Club" counts.
- Lena Fischer has no text, so the reference counts. Priya Nair has an empty one, and so is in no organization.
- "Example Events" had another name when Ines Costa was added. The text still has that name, and so has the reference, so both count. What is shown is the name now.
- Marco Rossi is in a club that was removed. Its name is still known.
- Karl Weber has a text instead of a reference in `member-of`, which is unknown.

```
Example Events  binc.organization  [work]  uid=9b0d7c1a-3d5e-4f0e-8f5b-1c2d3e4f5a03  text=Everything for a party  logo=PNG, 69 bytes  added=2026-12-27T10:00:00Z  #1
  binc.contact  kind=email  value=office@example.com  #2
  binc.contact  kind=address  value=1 Example Street\nExampletown  #3
  Their page  binc.bookmark  url=https://example.com/  #4
  Accounting  binc.organization  #5
    binc.contact  kind=email  value=invoices@example.com  #6
  Others  binc.folder  #7
    Kitchen  binc.organization  #8
Walter Sobchak  binc.person  organization=Accounting  member-of=Accounting (#5)  #9
Nora Lind  binc.person  organization=Another Company  #10
Tom Reed  binc.person  organization=Garden Club  member-of=Accounting (#5)  #11
Lena Fischer  binc.person  member-of=Example Events (#1)  #12
Ines Costa  binc.person  organization=Events and More  member-of=Example Events (#1)  #13
Priya Nair  binc.person  organization=  member-of=Example Events (#1)  #14
Marco Rossi  binc.person  organization=Chess Club  member-of=Chess Club (#999)  #15
Karl Weber  binc.person  organization=Kitchen  member-of=Kitchen  #16
Not one for others  organization  #17
```

## Decisions

By the spec owner on 2027-01-01, all as proposed:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Is it a type of its own? | Yes | A `kind` in `binc.person`. Programs that don't know it would show a company as somebody. |
| 2 | Does a person get `member-of` next to `organization`? | Yes | Only the text, as before |
| 3 | Are organizations in an organization its parts? | Yes, as rooms in a [place](place.md) | A reference to the larger one |

## Changes

- 2026-12-27: The first draft
- 2027-01-01: Accepted, with example files
