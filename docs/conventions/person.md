# `binc.person`

Somebody, in an address book or anywhere else. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | vCard |
|---|---|---|
| `organization` | String | `ORG` |
| `birthday` | A day, or a day in every year if the year isn't known | `BDAY` |
| `photo` | Image, [in the document](../spec-proposals/sp10-binary-and-arrays.md), as small as it is shown | `PHOTO` |
| Nodes of type `binc.contact` in it | How to reach them, see below | `EMAIL`, `TEL`, `ADR`, `URL` |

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

Somebody who takes part in a [task](task.md) or an event, as a node in it.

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

[`people.binc`](examples/people.binc) and [what is in it](examples/people.json). Some have everything, and some only a name. Donny has a birthday that isn't a day, and a kind of contact that is unknown. The last two have other types, so they
aren't people for a program that follows this page.

```
Bowling team  #1
  Walter Sobchak  binc.person  uid=2f1c1c1e-5a0b-4a57-8a55-6f7d6a1d9a10  organization=Sobchak Security  birthday=1946-05-01  #2
    binc.contact  kind=email  value=walter@example.com  label=work  #3
    binc.contact  kind=phone  value=+1 555 0100  #4
    binc.contact  kind=address  value=1 Example Street\nLos Angeles  label=home  #5
    binc.contact  kind=url  value=https://example.com/walter  #6
  The Dude  binc.person  birthday=--12-04  photo=PNG, 69 bytes  #7
Maude Lebowski  binc.person  #8
Donny  binc.person  birthday=in May  com.example.color=red  #9
  binc.contact  kind=ham-radio  value=KD9XYZ  com.example.band=40  #10
  League 1990  com.example.trophy  #11
Not a person for others  person  #12
Not known yet  binc.person2  #13
```

[`assigned.binc`](examples/assigned.binc) and [what is in it](examples/assigned.json). Tasks with people from the same document and from `people.binc`. Some have other names now than in the reference, and some can't be found:

- "Wash the car" and "Clean the shoes" mean nodes that are gone. For the second one, not even the name is known.
- "Drive the limousine" uses a document that doesn't exist.
- "Oil the lane" has a text and not a reference.

```
Jackie Treehorn  binc.person  #1
League  #2
  Order drinks  binc.task  assignee=Jackie Treehorn (#1)  #3
  Bring the rug  binc.task  assignee=Walter (People#2)  #4
  Wash the car  binc.task  assignee=Theodore (People#999)  #5
  Clean the shoes  binc.task  assignee=#998  #6
  Drive the limousine  binc.task  assignee=Brandt (Others#2)  #7
  Oil the lane  binc.task  assignee=Maude  #8
  Prepare the final  binc.task  assignee=Walter Sobchak (People#2)  #9
    Dude  binc.participant  person=The Dude (People#7)  reply=accepted  #10
    Jackie Treehorn  binc.participant  person=Jackie Treehorn (#1)  reply=declined  #11
    Somebody from the bar  binc.participant  #12
```

## Changes

- 2026-12-23: The first version
