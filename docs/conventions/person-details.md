# More about a person

Status: **draft** of 2027-01-01, to be decided. Nothing of it is built.

[`binc.person`](person.md) has a name, an organization, a birthday, a photo and ways to reach somebody. An import of an address book loses the rest. These are the fields that most address books have. By [rule 4](../conventions.md#4-a-convention-only-grows), all of them can be added now: programs that don't know them show the same as before.

| New field of `binc.person` | Value | vCard |
|---|---|---|
| `job-title` | String, such as `Head of accounting` | [`TITLE`](https://www.rfc-editor.org/rfc/rfc6350.html#section-6.6.1) |
| `nickname` | String: what people call them | [`NICKNAME`](https://www.rfc-editor.org/rfc/rfc6350.html#section-6.2.3) |
| `sort-by` | String: where the name is in a list, such as `Lind, Nora`. Missing: the name. | `SORT-AS`, or made from `N` |
| Nodes of type `binc.person.day` directly in it | Other days than the birthday | `ANNIVERSARY`, `DEATHDATE` |
| Nodes of type `binc.relation` directly in it | Other people, and what they are to this one | [`RELATED`](https://www.rfc-editor.org/rfc/rfc6350.html#section-6.6.6) |

```
Nora Lind  binc.person  organization=Example Events  job-title=Head of accounting  nickname=Noa  sort-by=Lind, Nora  birthday=1984-06-02
  Wedding  binc.person.day  kind=wedding  day=2011-09-10
  Moved in  binc.person.day  day=--04-01
  Tom Reed  binc.relation  kind=spouse  person=→ Tom Reed
  Ida  binc.relation  kind=child
```

- **`job-title` belongs to `organization`.** Somebody with two jobs needs a node for each, which can be added later. vCard also has `ROLE`, which is hard to tell from a title. An import takes it if there is no title.
- **`nickname` is one text.** vCard has a list, and an import joins it with commas. A search looks here too.

## `sort-by`

The name stays one text, since [splitting it doesn't work everywhere](person.md). For sorting, no parts are needed: only the text that decides where somebody is in the list. It is never shown in place of the name.

- **An import makes it** from the family name and the given name, if the other program has both. A program that asks for a new person may suggest the last word first, and the person who types can change it.
- **Whoever changes the name also changes `sort-by`,** or removes it, in the same transaction. A program from before doesn't, and then somebody is at the old place in the list, with the right name.
- **How texts are compared** is up to the program, since it depends on the language.

## `binc.person.day`

| Field | Value |
|---|---|
| Name of the node | What it is, such as `Moved in` |
| `kind` | `wedding` or `death`. Anything else is shown as it is. Missing: only the name counts. |
| `day` | A day, or a day in every year if the year isn't known |

- **The birthday stays where it is,** in `birthday`.
- **It is a node, because there can be several,** and two people can add one at the same time. JSContact has [three kinds](https://www.rfc-editor.org/rfc/rfc9553.html#name-anniversaries), and no name for others.
- A calendar can show them every year, except for a day of death, if somebody doesn't want that.

## `binc.relation`

| Field | Value |
|---|---|
| Name of the node | The name of the other person, also if nothing else is known |
| `kind` | What the other one is to this one: `spouse`, `partner`, `child`, `parent`, `sibling`, `friend`, `assistant`, `emergency`. Anything else is shown as it is. |
| `person` | Reference to the other person, if there is one |

- **It has the same form as [`binc.participant`](person.md#bincparticipant),** and the name is shown in the same way.
- **It is written once,** in one of the two. If Ida is a `child` of Nora, a program can show Nora as a parent of Ida, but doesn't add that by itself. Otherwise the two could say different things.
- Most words are those of vCard. `partner` and `assistant` aren't there, but common.

## Importing an address book

What nobody has a field for should be kept in the document, as attributes with a name of the program that imports. **Nothing of this was tried with a real address book.** How programs write days and relations with names of their own is not known here, and it is the part that most often has no standard.

## Not in it

| | Why |
|---|---|
| Given name, family name, titles such as `Dr.` | `sort-by` is enough for lists. An export has to guess the parts. |
| Pronouns, and how to address somebody | JSContact has them. One text, `pronouns`, would be easy to add when a program wants to show it. |
| Hobbies, languages | `text` and tags |
| What only I think of somebody | In a document of one's own, with [`about`](about.md) |

**A shared address book tells everybody what is in it,** also about children and days that somebody didn't give away themselves. Rights are for whole documents, so a program says who can read it before it adds such fields from an import.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Are `job-title`, `nickname` and `sort-by` added as texts? | **Yes.** They are the fields that are missed first, and nothing depends on them. |
| 2 | Is one text for sorting enough, without given and family names? | **Yes.** The price is an export that guesses. The other way is two more fields, which are wrong for many names, and which every program has to keep in step with the name. |
| 3 | Are other days nodes with a name of their own? | **Yes.** An attribute for each kind would be shorter, but `Moved in` has no kind. |
| 4 | Do relations come now? | **Yes,** in the same step, because an import can't bring them back later. They can also wait: of all five, they are the least used. |
| 5 | Is a real address book tried before this is accepted? | **Yes,** one of the spec owner's, on their own computer, and nothing of it gets into the repository. |

## Changes

- 2027-01-01: The first draft
