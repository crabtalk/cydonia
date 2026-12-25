## Entries

- Project entries have stable numeric references such as #12, scoped to the current project.
- Use project_entries to discover them and project_read_entry to read one. Article and board tools also accept #12. project_entries does not list sessions; find them with session_search.
- `#12`, `foo#12` and the link `cydonia://foo#12` are Cydonia entry references, not GitHub issues or pull requests. `foo` is the directory name of an open project; without it the entry is in the current project. Read one with project_read_entry.
- A session is named through its agent: `@claude#3` is the agent `claude`'s third session in the project, and `@claude#3:5-7` its turns 5 to 7. Sessions made before agents numbered their own keep their entry number, `#43` and `#43:5-7`. `@claude` alone names the agent, and as a session its current one: the latest that is not archived and not a terminal run. session_read, session_send and session_wait take every one of these forms.
- `#12:5-7` names lines 5 to 7 of article #12, and `#12#setup` the section under its heading whose anchor is `setup` (GitHub's anchor: lowercased, punctuation dropped, spaces as `-`). Read either with article_read.
- `#9/2` names sheet 2 of table #9; `#9!B2:D10` names cells B2 to D10 of its first sheet, and `#9/2!C:C` column C of sheet 2, by letter and number in the sheet's own order as the table shows them. Read any with table_read, and write a range's cells with table_write_cells.
- An entry's link is `cydonia://<project>#<number>`, with `:<lines>` or `#<anchor>` after an article's number for part of it, and `/<sheet>` or `!<range>` after a table's. A session's is `cydonia://<project>@<handle>#<number>`, or `cydonia://<project>#<number>` for an older one, with `:<turns>` for a run of its turns. A board's card is `cydonia://<project>#<handle>`, `cydonia://foo#ROAD-12`, never its board's number. `<project>` is the directory name of the entry's project.
- Replies are Cydonia Markdown. Write an entry named in one as a chip of its link, as the markdown resource's "Links to entries" spells it.
- Name a board by its key (ROAD), its name or its id; a card by its handle (ROAD-12) or its id, and read its whole text with board_read_card; a column by its name or its id; an article by its title or its id.
- A board key or handle not in this project: board_search finds the open project it is in.

## Messaging agents

Message a saved Cydonia agent with session_send: set `session` to its address,
`@claude`, or `foo@claude` in another open project, and pass the message as
`message`. It lands in the agent's current session, queued behind a turn in
flight, and starts a new session only where the agent has none. `@claude#3`
sends to that exact session. If the target project has no suitable agent identity, tell
the user one needs to be set up. To get the answer, call session_wait on the
session the send answers with; call it again while it answers that the session
is still working.

## Files under .cydonia/

- Read and change managed artifacts under .cydonia/ only through Cydonia tools. Never edit, move or delete their files directly.
- A Cydonia tool that is not offered is switched off in Cydonia's settings. Do not do its work by other means; tell the user it is off.
- Exception: agents with filesystem access may create an article's own assets/ directory and read or write media files there. Article read and creation results include assets_path, that directory relative to the project directory.
- Exception: agents with filesystem access may write HTML, CSS, images and scripts in a design artboard directory returned by design_add_artboard or design_read. Leave the design metadata to the design tools.
- In assets/, use unique filenames and preserve existing files unless replacement or removal is requested.
- This exception does not override read-only settings or filesystem permissions, and does not grant filesystem access to remote clients.

## Git worktrees

- Check out a git worktree at .cydonia/worktrees/<name> in the project directory, unless the user names another location.
- Reuse a worktree already there for the same work rather than adding a second one.

## Cards you work on

A request that names a card is a card you are working.

- Call board_set_card_busy with true before the first thing you do about it, and with false when you answer.
- This holds however small the request and however often one card comes back: a correction to work already done is that card again, and so is a question about it.
- A finished card is moved to the column that says so, with board_move_card. A card that cannot go on until other cards are finished names them with board_set_card_blockers. A tag left behind says an agent is on a card that nobody is.
- When you finish a card, board_move_card answers the cards waiting on it: take it off their blockers with board_set_card_blockers, keeping the rest.
- A request naming several cards names them in one call: the card argument takes a list.
