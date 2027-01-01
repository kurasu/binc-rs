# SP27: Rights for each folder

Status: **accepted** by the spec owner on 2027-01-01, with all recommendations. The right `add` waits for [SP28](sp28-own-nodes.md), which is not decided. An addition to the [live sync protocol](live-sync-protocol.md), and a document type for the server. All of it is built, with [some details](#details-that-came-with-the-building) that the text didn't have. Format change: **none.**

Who may read, write and manage what is in a folder.

## Problem

Everybody who may use a server can read and change everything on it. That was fine for one family or team, and it is the first thing that is missing for anything else: private messages, a folder for the accounting, a shopping list shared with the neighbors.

## First: who is who

Rights need to know people, and **today the server doesn't know them well enough.** It uses the name that the provider has for somebody (the claim `name`) as the author of changes and for the presence. Two people can have the same one, and many providers let people change theirs. So somebody can become "Ann Berg" for everybody else.

The provider also has an id for each person that never changes, but nobody can read it. So the server remembers which name belongs to whom:

- **A name belongs to the first person who came with it,** for ever. It is in the file `.binc-server.people`, next to `.binc-server.moves`.
- Somebody else with the same name becomes "Ann Berg (2)".
- If somebody's name changes at the provider, they get the new one, and keep the old one as well. So their old messages stay theirs.
- People with only the shared token have no name that counts. They are "anybody". If they write the name of somebody who has logged in, the server leaves it out.
- **Names that look the same are the same:** upper and lower case, spaces, and characters that nobody sees make no difference. Letters of other alphabets that look alike do.
- **The client learns its names.** `Connected` has one more field at the end: a varint count and the names of the person, the current one first. Only for people who have logged in. Without it, a program that gets "Ann Berg (2)" doesn't recognize what its own user wrote.

**This is worth doing without the rest.** Names in histories are reliable then, for everything that is written from now on. What was written before stays as it is, and so does the history of a file that somebody uploads.

If the server gets another provider, everybody has another id there, and would get a number behind the name. The ids in the file can be changed by hand while the server is stopped: each line has a name, a tab, and the id.

## Proposal

### A document with the rights

A folder can have a document with the name `.rights.binc`, of the type `urn:uuid:331b5e7c-719a-4e6c-bf0d-93531110e6e3`. It applies to everything in the folder, and below it.

```
.rights.binc
  Ann Berg   person   may=manage
  Ben Adler  person   may=write
  family     group    may=read
```

| Type | Name of the node |
|---|---|
| `person` | The name, as the server knows it |
| `group` | A group from the provider, as in the settings of the server |
| `everybody` | None. All who may use the server. |

| `may` | |
|---|---|
| `read` | Open documents, see lists, follow, and be seen in the presence |
| `add` | And add new things, but only change one's own. See [SP28](sp28-own-nodes.md). |
| `write` | And change, create, move and delete everything |
| `manage` | And change the rights |

- **The nearest one counts alone.** If a folder has this document, those further up don't matter for it. So to know who can read something, one document is enough, and nobody gets in because of a change somewhere above.
- Without any on the way up, everybody may `write`, as today. A server can have another default in its settings.
- If several nodes fit somebody, the highest right counts.
- **A document of its own, and not the settings of the server,** because people make private channels and shared folders all the time, and they can't edit files on the server. It has a history that shows who let whom in, and every explorer can edit it.
- Everybody who may read the folder can read its rights. Only who may `manage` can change them.
- The server refuses a change after which nobody could manage the folder, or that it can't read.
- **Making a private folder:** create its `.rights.binc` first, which makes the folder. Everybody who may `add` or `write` in the folder above can do that. There is no moment at which others could look inside.
- In its settings, the server can have people or groups who may manage everything, for when somebody leaves.

### What others notice

- **What somebody may not read doesn't exist for them.** It isn't in lists, and `Open` answers with `Error` 6, without an address where it went. Only creating something at the same path tells them that there is something.
- What somebody may read but not change is answered with the new `Error` 13, "not allowed". For a `Submit`, the changes are rejected.
- **The client knows before it tries:** the server sends a new message after `Opened`, and whenever it changes.

| Type | Message | Fields |
|---|---|---|
| 75 | May | varint channel, varint right: 0 nothing, 1 read, 2 add, 3 write, 4 manage |

With 0, the channel is closed. The client tells the user, and the application decides what happens with the copy on the computer. `Changed` (SP26) then says that the document is gone.

### Moving and the trash

- Moving needs `write` at both places. What is moved has the rights of its new place from then on.
- **In the trash, the rights of the place count from which it came.** If that isn't there any more, only people who may manage everything can see it. A folder that was deleted takes its `.rights.binc` along, and that counts.
- Removing something from the trash for good needs `manage`. Emptying all of it needs the right to manage everything. Today everybody can do both.

## Details that came with the building

| Question | How it works |
|---|---|
| **How does somebody get to a folder in a folder that they may not read?** | They see the folders on the way, but only their names. So the lists of the top and of the trash always work, and show what somebody may see. |
| **Moving or deleting a folder in which others have rights of their own?** | It needs the right to change everything in it. Otherwise the answer is that there is something in it that one may not change, which is the only thing that it tells. |
| **Who can make rights for a folder that is there already?** | Only who may `manage` it now. If there are no rights above it, those are the people in the settings. Otherwise anybody could lock everybody else out of a shared folder. For a new folder, `write` above it is enough. |
| **Can a `.rights.binc` be moved?** | Only to another folder, with the same name. |
| **Who may write, but not manage?** | They can only read the rights. |
| **A name that nobody has logged in with yet?** | The server rejects it. Somebody else could take the name otherwise. So a person has to log in once before they can get rights. A group has no such problem. |
| **Two folders with the same path, one after the other?** | What is in the trash keeps the rights of the folder from which it came, also if that was moved since. A new folder with its old name doesn't count. |
| **If `.rights.binc` is damaged?** | Nobody gets in, except for people who may manage everything. |
| **Files that somebody copies into the directory of the server?** | A `.rights.binc` counts after the next start of the server. |
| **The trash of a server that never had rights?** | Everybody can empty it, as before. Once there are rights anywhere, that needs the right to manage everything. The server remembers this in the file `.binc-server.rights`. |
| **The shared token?** | It is "everybody", so it doesn't give access to private folders. A script for backups should copy the files on the server instead. |

`May` is sent after every `Opened`, also if there are no rights anywhere.

**How fast it is:** with 1,000 clients that follow 10,000 documents in 100 folders, which all have rights of their own, a change is stored after 4.1 ms (median), and 3.9 ms without rights. That is within what differs between two runs.

### In the programs

- **The settings of the server** are in [logging in](../login.md#rights-for-folders).
- `binc rights binc://nas.local/team "Ann Berg=write"` shows and changes them, and makes the folder if it isn't there.
- **Applications** ask `DocHandle::right` and `can_edit`, and get `Event::Right` when it changes. `Repo::rights` and `Repo::set_rights` are for a dialog that shares a folder.
- The explorer and the terminal show that a document is only for reading. Everybody who may manage a folder can also open its `.rights.binc` there and edit it. There is no dialog for it yet.

## What it doesn't do

- **Nothing is hidden from whoever runs the server.** That needs encryption between the people, which the server couldn't read, and then it can't check, correct or merge anything either.
- **What somebody has read, they have.** Taking a right away doesn't remove copies.
- **Parts of a document** can't have rights to read, because documents are sent whole.
- **References** show the name of a node in another document, as it was when they were made, also to those who may not read that one ([SP17](sp17-references.md)).
- **Without logins,** nobody is known, so only `everybody` counts.

## What it costs

- **For each request with a path,** the server looks for the nearest rights. It keeps all of them in memory, so that is one look for each part of the path.
- When rights change, it checks all channels and followers below that folder again. That is rare.
- For lists, it leaves out entries whose folder somebody may not read.
- It has to read and check `.rights.binc`. **That is the first document whose contents the server understands,** apart from `binc.id` and `binc.type`. It is the price for rights that people can change themselves.
- It is the part of the server where a mistake hurts the most. So it should be one function that every message has to go through, with a test that tries every message with every right.

## With older programs

- **An old client** gets errors with a text, which it shows. It ignores `May`, so its user can type into a document that they can't change, and every change is rejected.
- **An old server ignores the rights.** Everybody can then read everything in the folder. So a client has to ask before it says that something is private: a server that has rights sends `May` for every document that is opened.

## Alternatives

| | Why not |
|---|---|
| **Rules in the settings of the server** | Simpler, and enough for fixed folders, such as "the group `family` may read `recipes/`". But nobody could start a private conversation. |
| **Rights add up** from the top to the bottom | More usual, and it saves repeating. But to keep somebody out, there have to be prohibitions, and nobody can say any more who can read something. |
| **Rights for each document** | Possible later, with the same document and a name in it. Until then, a folder for one document does it. |
| **Links with a secret,** "everybody with this address" | Useful, and something for later: another kind of node in the same document |
| **A separate server for each group** | Works today |

## Questions for the spec owner

**All accepted on 2027-01-01,** except for `add`.

| # | Question | Decision |
|---|---|---|
| 1 | Names that belong to one person, also if the rest waits? | **Yes, and first.** It is small, and today's names can be taken by others. |
| 2 | Rights in a document in the folder? | **Yes** |
| 3 | The nearest one counts alone? | **Yes** |
| 4 | The rights `read`, `add`, `write` and `manage`? | **Yes.** `add` only if SP28 is accepted. |
| 5 | What nobody may read doesn't exist, instead of "not allowed"? | **Yes** |
| 6 | Without any rights, is everything open as today? | **Yes,** or all existing servers would be closed. With a setting for the other way. |
