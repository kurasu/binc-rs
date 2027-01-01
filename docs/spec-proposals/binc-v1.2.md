# binc v1.2, draft

Started 2026-12-27. This is for what takes longer to decide than [binc v1.1](binc-v1.1.md) should wait. The spec owner decides what goes in, and how.

**Nothing in v1.1 may depend on this.** v1.1 can be published without it.

## In the draft

| What | Proposal | Ids |
|---|---|---|
| Texts with formats, and edits of ranges in texts, strings and names, which several people can make at the same time | [SP19](sp19-texts.md) | 87–90 |
| The rules for these edits, and cursors in the presence, for version 3 of the [live sync protocol](live-sync-protocol.md) | [SP19](sp19-texts.md#the-live-sync-protocol-version-3) | |

Units were here as well, until the spec owner moved them to [v1.1](binc-v1.1.md) on 2027-01-02.

The answers in SP19 are where it stands. All of them can still change, until v1.2 is published.

## To be worked out

- **References to large media** outside of the document, for applications that don't want them in the file, such as the pictures in a text. That they are not embedded there was decided on 2026-12-22. Still open: what a reference looks like.
  The spec owner moved this here from v1.1 on 2026-12-27. [SP22](sp22-files.md) is a proposal for it and for all other files, which is not decided.
- **Marks on ranges of a text,** which comments on words and suggestions need: [SP23](sp23-marks.md), a proposal of 2027-01-01, which is not decided.
- **Conditions on a change,** "only if nobody has changed this since", for version 3 of the live sync protocol: [SP25](sp25-conditions.md), a proposal of 2027-01-01, which is not decided.

The ideas behind them, and those that were left out, are in [operation-ideas.md](../operation-ideas.md).

## Until then

- **Programs treat texts as part of the v1.1 draft.** binc-rs has the operations and the rules, and announces version 2 of the protocol. There is no switch for it.
- **Nobody uses the ids 87 to 90 for anything else,** also not in v1.1.
- For a program that only knows v1.1, these are unknown operations: it skips them, shows the rest, and opens the document read-only.
- A server that only knows v1.1 stores such edits without moving their positions. So editing a text together needs a server that has SP19, and programs can't tell yet whether it does.
- Documents with texts may have to be converted, or can't be read any more, when something changes. Only the demo editor `binc-text` makes them.
