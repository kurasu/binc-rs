# Tasks that repeat

Status: **draft** of 2027-01-01, to be decided. Nothing of it is built.

Watering the plants every Monday, paying the rent, a habit for every day. Until now, a [`binc.task`](task.md) is done once and for all.

## The problem

- **A program that doesn't know about repeating completes the task for good.** That can't be prevented, so it has to be possible to see what was meant.
- **Two people can finish the same one at the same time.** There must not be two next ones then.
- **Somebody finishes it late,** or early. The next one is either on its usual day, or some time after it was really done.

## Proposal

**There is one node, and it moves on.** It always is the next time that the task has to be done.

| New field of `binc.task` | Value | iCalendar |
|---|---|---|
| `repeat` | String: the same rules as for an [event](event.md#repeating), such as `FREQ=WEEKLY;BYDAY=MO` | `RRULE` |
| `repeat-from` | Missing, or `due`: the usual days count. `completed`: the day when it was done counts. | |
| Nodes of type `binc.task.time` directly in it | The times before, see [below](#the-times-before) | |

```
Water the plants  binc.task  due=2027-01-11  repeat=FREQ=WEEKLY;BYDAY=MO  assignee=→ Nora Lind
  The ones on the balcony  binc.task
  binc.task.time  of=2027-01-04  status=completed  completed=2027-01-05T17:20:00Z
  binc.task.time  of=2026-12-28  status=cancelled
Change the filter  binc.task  due=2027-03-01  repeat=FREQ=MONTHLY;INTERVAL=3  repeat-from=completed
```

- **The rule counts from `due`,** or from `start` if there is no `due`. Without both, it has no effect.
- **A program that can't read the rule** shows it as text, and asks before it completes the task for good.

### Finishing one

In one transaction:

1. `due` is the next time of the rule: **the first one after the old `due` that isn't before today.** So somebody who was away for a week doesn't have to finish seven. With `repeat-from=completed`, the rule begins today instead, and the next one is after today. The time on the clock stays.
2. `start` moves by as many days as `due`, and so do planned times of the smaller tasks in it.
3. `status` and `completed` are removed, and the smaller tasks that were `completed` are open again. Those that are `cancelled` stay so.
4. If the rule has a `COUNT`, it is less by the times that have passed.
5. A `binc.task.time` is added for the old one.

**If there is no next time,** the task is `completed`, as any other.

**Two people at the same time** write the same values, because both start from the same `due`. The one exception is `repeat-from=completed`, if they do that on different days: then the later one wins. Nothing is there twice, except for the record of the time before, and two of those with the same `of` are one.

**Skipping one** is the same, with `cancelled` in the record. **Ending all** is removing `repeat`, or completing the task without moving on.

### If it is completed anyway

A program from before writes `status=completed`, and leaves `repeat`. So:

**A task with a `repeat` that is `completed` is only done for this time.** If the rule has a next time, a program that knows this shows the next one as open, on its day. It doesn't change the document because it was opened, and moves the task on when somebody edits it. To end a task for good, `repeat` has to be removed.

In the program from before, it is done until somebody moves it on. The same is true for its [reminders](reminder.md), which are silent for a completed task.

### Moving one

If somebody moves only this time from Monday to Wednesday, `due` changes, and the next one should be on Monday again. That works if the day is in the rule. So **a program always writes it there:** `FREQ=WEEKLY;BYDAY=MO`, and not only `FREQ=WEEKLY`. With `INTERVAL`, a time that was moved to another week moves the rest along.

## The times before

| Field of `binc.task.time` | Value |
|---|---|
| `of` | What `due` was, or `start` |
| `status` | `completed` or `cancelled` |
| `completed` | A moment |
| `person` | Reference to who did it, if that is known |

They are for everybody who wants to know when it was done last, and for habits. **They are optional:** a program can leave them out, and anybody can remove old ones. One has about 50 bytes, so a habit for every day takes less than 20 kB a year.

The history of the document knows the same, but only until it is removed, and it is slow to ask.

## Other ways

| | Why not |
|---|---|
| **As events do it:** the task stays as it is, with a node for each time that is done | `due` stays at the first time for ever. A program from before shows a task that is overdue by years, and completing it ends all of them. |
| **A new node for each time,** and the old one stays completed | Simple, and programs from before see the right tasks. But two people who finish one at the same time make two next ones. References, comments and files stay with the old one. |
| **A type of its own,** `binc.task2` | Programs from before would show nothing at all. What they show now is right, and what they do wrong can be seen. |

What others do, as their manuals say: [Org mode](https://orgmode.org/manual/Repeated-tasks.html) moves the date of the one entry and opens it again, and can count from the old date, from the old date until it is in the future, or from today. [Todoist](https://www.todoist.com/help/articles/introduction-to-recurring-dates-YUYVJJAV) moves it
too, never to a day that has passed, and has a second form that counts from the day it was done. In [JSCalendar](https://www.rfc-editor.org/rfc/rfc8984.html#section-4.3.3), a rule counts from `start`, or `due` without that. Neither that nor iCalendar seem to have anything for counting from the day when it was done. How
calendar programs really store a repeated task that is done once **was not looked into,** and has to be before an export is written.

## What it needs

Nothing in the format. In programs: `binc-conventions` would have finishing, skipping and the next time of a task, since every program that completes tasks needs them. That includes `binc-todo`, the explorers and `binc`. **The ones that don't get it complete such tasks for good,** so all of ours should have it before the first one offers it.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | One node that moves on? | **Yes.** It keeps its references and comments, and two people can't make two next ones. |
| 2 | Is a `completed` task with `repeat` only done for this time? | **Yes.** Otherwise, each program from before ends the series without anybody noticing. |
| 3 | Is `repeat-from` there from the start? | **Yes.** It changes what the rule means, so it [can't be added later](../conventions.md#4-a-convention-only-grows). |
| 4 | Are times that were missed left out? | **Yes,** as Todoist does. Somebody who has to do each one, such as paying the rent for three months, needs the other way. It could be a third value of `repeat-from`, but then it has to be there from the start as well. |
| 5 | Are the times before kept as nodes? | **Yes, optional.** Without them, "when did I do that last?" has no answer, and habits can't be shown. |

## Changes

- 2027-01-01: The first draft
