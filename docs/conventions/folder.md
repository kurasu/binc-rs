# `binc.folder`

A group that people make to keep things in order, such as "Recipes" or "Next year". The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text` and tags](../conventions.md#7-fields-that-several-types-have).

| Field | Value |
|---|---|
| Name of the node | What it is called |
| `text` | String: what belongs in it |
| Tags | Labels that people choose |
| Nodes in it, of any type | What is in the folder, in the order that people have chosen |

- **It only groups.** Programs look through it, as through every node that they don't know. A task in a folder in another task is still a part of that task.
- **What has to be directly in something isn't found in a folder,** such as those who take part in an event, or the links of a task. They belong to the folder then, and stay in the document.
- **No program may need one.** Everything can be there without a folder, and folders can be in each other.
- **An empty one is still a folder,** and is shown.
- **Removing one removes everything in it,** as with every node. A program says so before, or moves the contents out.

## Nodes without a type

They group as well, and that stays so: they are in documents from before, and generic tools make them. A program shows one as a folder if something is in it that it knows. An empty one can be anything, so it is left alone and not shown.

A program that makes a new folder gives it this type. It doesn't have to convert others.

## Not for what programs look for

A folder belongs to people, who rename it, move it, or make a second one with the same name. If a program needs to find a group, such as the rows of a table, that is a type of its own.

## Not in it

A color, an icon, how its contents are sorted, and whether it is open. The last one is different for each person. All others can be added later.

## Examples

[`bookmarks.binc`](bookmark.md#examples) has two folders, one of them empty, and three groups without a type. In the `.json` files, `folders` only has those with the type.

## Decisions

By the spec owner on 2026-12-24:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Is there a type for groups that people make? | Yes, but it is optional. No type means that nothing is known about a node, and not that it is a folder. Only a type can define fields such as `text`. | Only nodes without a type, as decided at first for [bookmarks](bookmark.md#decisions). There is one way to group then, and empty folders can't be told from other nodes. |

## Changes

- 2026-12-24: The first version
