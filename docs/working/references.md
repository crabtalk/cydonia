---
title: References
description: How to name an entry, a card, an agent, a run of turns in a session, or part of an article, in this project or another.
---

A reference names something in a project in a short form that you and agents can both write.

## Forms

| Reference | Names |
| --- | --- |
| `#12` | Entry 12 in this project |
| `#12:5-7` | Lines 5 to 7 of article #12 |
| `#12#setup` | The section under the heading of article #12 whose anchor is `setup` |
| `#9/2` | Sheet 2 of table #9 |
| `#9!B2:D10` | Cells B2 to D10 of table #9's first sheet |
| `#9/2!C:C` | Column C of table #9's sheet 2 |
| `DEV-12` | Card DEV-12 in this project |
| `@claude` | The agent whose handle is `claude` |
| `@claude#3` | That agent's third session in this project |
| `@claude#3:5-7` | Turns 5 to 7 of that session |
| `#43:5-7` | Turns 5 to 7 of session #43, a session made before agents numbered their own |
| `cydonia#12` | Entry 12 in the project `cydonia` |
| `cydonia@claude#3:5-7` | Turns 5 to 7 of `@claude#3` in the project `cydonia` |

Written without a project, a reference means the project you are in.

## As a link

Written after `cydonia://`, a reference is a link: `cydonia://cydonia@claude#3:5-7`. In an article or a session it opens the entry in a drawer at the foot of the pane, or shows it as a chip or a card — see [Articles](./articles.md#links-to-sessions-articles-and-boards). A session's turns can be copied as a link from the session itself — see [Sessions](../agents/sessions.md#linking-turns).

## Entries and cards

`#12` is the number an entry carries — see [Projects and entries](./projects.md). `DEV-12` is a card's handle: its board's key and its number on that board — see [Boards](./boards.md).

## Agents and sessions

`@claude` is an agent's handle. Each agent numbers its own sessions in a project, the way a board numbers its cards: `@claude#3` is its third. A number is never given twice, even after its session is deleted. An agent made again with a deleted agent's handle goes on from that agent's sessions in the same project; in another project it starts from 1.

An agent's handle can be changed in its editor. Its sessions are then named by
the new one, and links written with the old one still work. If another agent
takes the old handle, `@claude` names that agent, and `@claude#3` still opens
the session it did.

Sessions made before agents numbered their own keep the number they had, such as `#43`, and every reference to them still works.

## Finding an entry

`@` in an article or a message lists the agents whose name or handle holds what you type, this project's first, and then the entries and cards it names. The search palette lists the entries and cards alone. Both follow this order; `@` leaves sessions out, which the search palette lists.

1. The entry whose number or board key you typed exactly: `#43`, `cydonia#43`, `43`, `DEV`.
2. Cards whose handle starts with what you typed, the exact one first: `DEV-12`, `DEV-1`, `bezel#DEV-12`. A number alone, such as `12`, names this project's cards of that number on every board.
3. Entries whose title or one of whose labels starts with what you typed.
4. Entries whose title or one of whose labels contains it, and entries whose number or board key starts with it: `#4`, `DE`.
5. Sessions whose agent's name contains it.
6. In `@` alone, cards whose text contains it: this project's first, archived boards last.

- Titles, labels and card text are matched in every open project; numbers, keys and handles in this project, or in the one named before the `#`.
- What you type is matched against labels as a label is written, so `Machine Learning` finds `machine-learning`.
- With a `#` in what you typed, only numbers, keys and handles are matched: `#12` names entry 12 and no card.
- Within each step, this project's entries come first, then the most recently changed.
- Archived entries come after every other match, unless named exactly.
- With nothing typed, `@` lists the agents and then this project's entries.

Picking an agent writes it as a chip. `@claude#` lists that agent's sessions,
newest first, and what you type after the `#` narrows them by number or title:
`@claude#11` leads with its eleventh session. This project's sessions come
before another's; `@cydonia@claude#11` lists those of the project `cydonia`
alone. An archived session is listed only for its exact number. `#` opens
nothing, so `#142` for a GitHub issue stays as you typed it.

Start with a kind's prefix to list that kind alone:

| Typed | Lists |
| --- | --- |
| `s:` | Sessions |
| `a:` | Articles |
| `b:` | Boards |

In the search palette, `s:review` lists the sessions matching `review`. A kind's prefix or a label's lists entries alone, no cards.

`l:` and a label lists the entries carrying that label, in every open project: `l:research` lists them all, `l:research plan` those matching `plan`. It follows a kind's prefix when there is one, as in `a:l:research`.

The search palette also lists the commands that match, and the entries whose text contains what you typed.

## Turns

A session is made of turns. Each turn begins with a message sent to the agent and holds everything the agent did in answer, up to the next message. Turns are counted from 1, in the order they happened.

- `:5` names one turn.
- `:5-7` names turns 5, 6 and 7. Both ends are included.

Turns can only be named on a session. `session_read` and `session_search` take and answer them — see [MCP](../agents/mcp.md).

## Lines and headings

On an article, `:5-7` names lines instead of turns, counted from 1 in its markdown as `article_read` answers it. A line range past the last line stops there.

`#setup` after an article's number names a heading by its anchor, and the section under it: from the heading to the next heading at its level or above.

- An anchor is the heading's text as GitHub writes it: lowercased, punctuation dropped except `-` and `_`, each space a `-`. `## Set up` has the anchor `set-up`, so `#12#set-up` names it.
- A heading whose anchor an earlier heading already has gets `-1`, `-2` and so on.
- Line numbers move when lines are added above them; an anchor moves only when its heading is renamed.

Opening one shows the article with that part at the top of the pane. Lines and headings can only be named on an article. `article_read` and `project_read_entry` answer that part alone, with its line numbers.

## Other projects

Put the project's name in front of the `@` or the `#` to reach something in another project: `cydonia@claude#3:5-7`, `cydonia#12`. The session tools take this form.

- The name is the last part of the project's folder: `~/repos/cydonia` is `cydonia`.
- The project must be open in Cydonia.
- When two open projects have the same name, the reference is refused and both paths are listed.
- A folder whose name contains a space, `#` or `:` cannot be named this way.
- Renaming a project's folder breaks references that use its old name.
