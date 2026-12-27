# binc v3, draft

Started 2026-12-27. This is for what takes longer to decide than [binc v2](binc-v2.md) should wait. The spec owner decides what goes in, and how.

**Nothing in v2 may depend on this.** v2 can be published without it.

## In the draft

| What | Proposal | Ids |
|---|---|---|
| Texts with formats, and edits of ranges in texts, strings and names, which several people can make at the same time | [SP19](sp19-texts.md) | 87–90 |
| The rules for these edits, and cursors in the presence, for version 3 of the [live sync protocol](live-sync-protocol.md) | [SP19](sp19-texts.md#the-live-sync-protocol-version-3) | |

The answers in SP19 are where it stands. All of them can still change, until v3 is published.

## To be worked out

- **References to large media** outside of the document, for applications that don't want them in the file, such as the pictures in a text. That they are not embedded there was decided on 2026-12-22. Still open: what a reference looks like.
  It should have a hash of the contents. The spec owner moved this here from v2 on 2026-12-27.

## Until then

- **Programs treat texts as part of the v2 draft.** binc-rs has the operations and the rules, and announces version 2 of the protocol. There is no switch for it.
- **Nobody uses the ids 87 to 90 for anything else,** also not in v2.
- For a program that only knows v2, these are unknown operations: it skips them, shows the rest, and opens the document read-only.
- A server that only knows v2 stores such edits without moving their positions. So editing a text together needs a server that has SP19, and programs can't tell yet whether it does.
- Documents with texts may have to be converted, or can't be read any more, when something changes. Only the demo editor `binc-text` makes them.
