# `binc.person`

Somebody, in an address book or anywhere else. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | vCard |
|---|---|---|
| `organization` | String | `ORG` |
| `member-of` | Reference to the [organization](organization.md#in-a-person), which counts [only if it has the same name as the text](about.md#a-reference-next-to-a-text) | |
| `added` | A moment | `CREATED` |
| `birthday` | A day, or a day in every year if the year isn't known | `BDAY` |
| `photo` | Image, [in the document](../spec-proposals/sp10-binary-and-arrays.md), as small as it is shown | `PHOTO` |
| Nodes of type `binc.contact` in it | How to reach them, see below | `EMAIL`, `TEL`, `ADR`, `URL` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links | |

The name is one text. Splitting it into given name and family name doesn't work everywhere, and can be added later for sorting.

**Not in it: who has which login.** The server writes a name as the author, which can change and doesn't have to be unique, and it doesn't tell the lasting id from the provider. So a program can't find out by
itself which person somebody is, and has to ask once. More would need a change to the protocol.

## `binc.contact`

| Field | Value |
|---|---|
| `kind` | `email`, `phone`, `address` or `url`. Anything else is shown as it is. |
| `value` | String. An address can have several lines. |
| `label` | String, such as `work` |

## `binc.participant`

Somebody who takes part in a [task](task.md) or an [event](event.md), as a node in it.

| Field | Value |
|---|---|
| Name of the node | Their name, also if nothing else is known |
| `person` | Reference to the person, if there is one |
| `reply` | Missing, `accepted`, `declined` or `tentative` |

## References to people

`assignee` and `person` are references ([SP17](../spec-proposals/sp17-references.md)), to the same document or to another one. To show one:

1. If the node can be found, it is what that is called now.
2. Otherwise it is the name in the reference. The person was removed, or the other document can't be opened, or not yet. The task still has somebody who is responsible, even if that name is empty.

A program that makes a reference writes the name into it, also for a person in the same document.

## Examples

[`people.binc`](examples/people.binc) and [what is in it](examples/people.json). Some have everything, and some only a name. Priya Nair has a birthday that isn't a day, and a kind of contact that is unknown. The last two have other types, so they
aren't people for a program that follows this page.

```
Planning team  #1
  Walter Sobchak  binc.person  uid=2f1c1c1e-5a0b-4a57-8a55-6f7d6a1d9a10  organization=Example Events  birthday=1980-05-01  #2
    binc.contact  kind=email  value=walter@example.com  label=work  #3
    binc.contact  kind=phone  value=+1 555 0100  #4
    binc.contact  kind=address  value=1 Example Street\nExampletown  label=home  #5
    binc.contact  kind=url  value=https://example.com/walter  #6
  Tom Reed  binc.person  birthday=--08-17  photo=PNG, 69 bytes  #7
Ines Costa  binc.person  #8
Priya Nair  binc.person  birthday=in May  com.example.color=red  #9
  binc.contact  kind=chat  value=@priya  com.example.order=2  #10
  Vegetarian  com.example.diet  #11
Not a person for others  person  #12
Not known yet  binc.person2  #13
```

[`assigned.binc`](examples/assigned.binc) and [what is in it](examples/assigned.json). Tasks with people from the same document and from `people.binc`. Some have other names now than in the reference, and some can't be found:

- "Cancel the lease" and "Return the keys" mean nodes that are gone. For the second one, not even the name is known.
- "Drive the van" uses a document that doesn't exist.
- "Water the plants" has a text and not a reference.

```
Lena Fischer  binc.person  #1
Office move  #2
  Order drinks  binc.task  assignee=Lena Fischer (#1)  #3
  Pack the books  binc.task  assignee=Walter (People#2)  #4
  Cancel the lease  binc.task  assignee=Karl (People#999)  #5
  Return the keys  binc.task  assignee=#998  #6
  Drive the van  binc.task  assignee=Marco (Others#2)  #7
  Water the plants  binc.task  assignee=Ines  #8
  Carry the desks  binc.task  assignee=Walter Sobchak (People#2)  #9
    Tom  binc.participant  person=Tom Reed (People#7)  reply=accepted  #10
    Lena Fischer  binc.participant  person=Lena Fischer (#1)  reply=declined  #11
    A neighbour  binc.participant  #12
```

## Changes

- 2026-12-23: The first version
- 2026-12-24: Links
- 2027-01-01: `member-of`, and `added`, which [all that people collect](../conventions.md#7-fields-that-several-types-have) has since 2026-12-27
