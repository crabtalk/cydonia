---
title: MCP
description: Cydonia as an MCP server, and the MCP servers it offers the agents it runs.
---

Cydonia speaks MCP in both directions: it serves a project's artifacts as tools
an agent can call, and it offers the MCP servers you add to the agents it runs.

## Cydonia as a server

The tool server is on by default. It is open while `serve` and the `sessions`
feature are both on.

```toml
[mcp]
serve = true
write = false
delete = false
```

`write = false` is a server an agent can read a board through and not change it.
The changing tools are left out of the list rather than refused on the call: a tool an agent can see is one it will spend a turn trying.

`delete` is read after `write`: `article_remove`, `board_remove`,
`board_remove_card`, `table_delete`, `table_delete_rows`, `table_delete_column`,
`table_delete_sheet`, `design_remove_artboard` and `film_remove_shot` are
offered only where both switches are on.
Archiving needs `write` alone — an archived entry is listed in the library
rather than gone.

### Connecting a client

The server speaks Streamable HTTP at `http://127.0.0.1:7457/mcp`, on loopback only. When that port is taken, as by a second Cydonia, it takes the next free one up to 7472; **Settings › MCP** shows the address in use.

It answers MCP 2026-07-28, with no handshake: each request names the revision in its `_meta` and repeats it in the `MCP-Protocol-Version` header. A client that starts with `initialize` is answered under 2025-06-18 instead.

```sh
claude mcp add --transport http cydonia http://127.0.0.1:7457/mcp
```

There is no token. A request carrying an `Origin` header is refused, so a web page cannot call it.

A client added by hand reaches every project the app has open, and names one per call with the `project` argument, the project directory's path. Sessions Cydonia runs are told their project and may leave it out.

A client on MCP 2026-07-28 that supports the tasks extension (`io.modelcontextprotocol/tasks`) gets `session_send` back as a task. It polls `tasks/get` until the session's turn ends, and the task's result is what `session_wait` would answer; `tasks/cancel` cancels the turn. Any other client gets the call's answer at once and waits with `session_wait`.

### Tools

| Area | Tools |
| --- | --- |
| Projects | `project_open`, `project_close`, `project_entries`, `project_read_entry`, `project_label_entry` |
| Articles | `article_list`, `article_read`, `article_search`, `article_highlights`, `article_add`, `article_edit`, `article_rewrite`, `article_rename`, `article_move`, `article_comment`, `article_comment_reply`, `article_set_cover`, `article_archive`, `article_remove` |
| Boards | `board_list`, `board_search`, `board_search_cards`, `board_read`, `board_read_card`, `board_add`, `board_rename`, `board_describe`, `board_archive`, `board_remove`, `board_add_column`, `board_rename_column`, `board_move_column`, `board_remove_column`, `board_add_card`, `board_rewrite_card`, `board_move_card`, `board_remove_card`, `board_set_card_busy`, `board_set_card_blockers` |
| Tables | `table_list`, `table_create`, `table_read`, `table_query`, `table_rename`, `table_write_column`, `table_insert`, `table_write_cells`, `table_delete_rows`, `table_delete_column`, `table_delete`, `table_add_sheet`, `table_rename_sheet`, `table_delete_sheet` |
| Canvases | `canvas_add`, `canvas_read`, `canvas_edit` |
| Designs | `design_list`, `design_add`, `design_read`, `design_add_artboard`, `design_move_artboard`, `design_rename_artboard`, `design_remove_artboard` |
| Films | `film_list`, `film_add`, `film_read`, `film_copy`, `film_set_size`, `film_add_shot`, `film_change_shot`, `film_move_shot`, `film_remake_shot`, `film_offer_take`, `film_set_captions`, `film_add_sound`, `film_change_sound`, `film_remove_sound`, `film_remove_shot`, `film_frames` |
| Sessions | `session_send`, `session_wait`, `session_read`, `session_search`, `session_rename` |
| Workspace | `workspace_focus` |
| MCP servers | `mcp_servers`, `mcp_refresh`, `mcp_add` |
| Browser | `browser_tabs`, `browser_open`, `browser_read`, `browser_screenshot`, `browser_scroll`, `browser_console`, `browser_inspect`, `browser_evaluate`, `browser_click`, `browser_type` |

A board is named by its key (`ROAD`), its name or its id; a card by its handle
(`ROAD-12`) or its id; a column by its name or its id; an article by its title
or its id. The entry references from [Projects and entries](../working/projects.md) work
wherever one of these is taken.

Keys are unique within a project, not across projects. `board_search` takes a key, a handle or a name, or a list of them, and answers every open project holding a matching board; the board tools then take that project.

`board_search_cards` finds text case-insensitively in the cards of a project's boards, and answers each matching card with its handle, board, column and the line it matched, at most 20.

`board_list`, `board_search` and `board_search_cards` leave archived boards out. Their `archived` argument says `include` to let them in beside the rest, or `only` for them alone; what an archived board lets through is marked `— archived`. Every other board tool reaches an archived board or its cards by name, key, handle or id, and so does a [reference](../working/references.md).

Several tools take a list where they take one thing, so a turn that touches
several is one call: `project_close` takes several paths; `article_move`,
`article_archive` and `article_remove` several articles; `board_search`,
`board_archive` and `board_remove` several boards; and `board_read_card`,
`board_add_card`, `board_add_column`, `board_remove_card`,
`board_remove_column`, `board_move_card` and `board_set_card_busy` several cards
or columns. Everything else about the call stays singular — one destination,
one column, one board. They are all or nothing: every name is resolved before anything is written, so a list with a typo in it changes nothing.

`article_read` and `project_read_entry` take part of an article as well as the whole: `#12:5-7` answers lines 5 to 7, `#12#setup` the section under the heading whose anchor is `setup`, each with the lines it is — see [References](../working/references.md#lines-and-headings). The other article tools take a whole article and refuse a part.

The session tools take [references](../working/references.md): `@claude#3`, a run of its turns (`@claude#3:5-7`), a session in another open project (`cydonia@claude#3`), and a session made before agents numbered their own (`#43`). `@claude` alone is that agent's current session: the latest one that is not archived and not a terminal run. `session_send` to an agent with none starts one; the other tools refuse.

- `session_send` queues a message as another session's next prompt, or sends
  it to an agent (`@claude`). The tool returns the session's ID and reference (such as
  `@claude#3`) before the agent answers.
  A terminal run returns its reference too. A message sent from
  a session starts with `from @claude#3:7`, the sender and the turn it was on, and
  tells the agent its last message in the turn is read as its answer.
- `session_wait` waits until a session has no turn in flight and no message
  queued, then answers the last message its agent wrote in that turn, or why
  the turn stopped: cancelled, failed, or the agent gone. It answers at once
  for a session already idle. Its `timeout` (50 seconds unless given, at most
  1800) ends the wait with an answer that the session is still working. A
  session cannot wait on itself, and terminal runs are refused.
- `session_read` answers turns of a session, the last 3 when none are named. Each tool call is one line unless `full` is asked for.
- `session_search` finds text case-insensitively in one session or every session in a project, archived ones included, and answers each matching turn as a reference such as `@claude#3:5`, at most 20.
- `session_rename` retitles the session that calls it, and no other. Where you titled the session yourself it is refused unless the agent sets `replace_user_title`, which it is told to do only when you asked for the rename; the new title then replaces yours.

`board_read_card` answers a card's whole text, its column, whether it is busy,
what it waits on and what waits on it, under its board's description.
`board_describe` replaces that description: the guide every agent working the
board's cards reads.

`article_search` finds text in the titles and Markdown of a project's articles,
archived ones included. `article_highlights` lists an article's `==highlighted==`
passages with their line numbers. `article_comment` files a note in an
article's margin without changing the article.

`table_query` takes read-only SQL over a project's tables and answers at most
1000 rows; `table_read` answers a page of one sheet's rows with their row ids,
which `table_write_cells` and `table_delete_rows` take, and the table's sheets.
The tools on rows and columns take a `sheet`, by its id or its name, and act on
the table's first sheet without one; `#12/2` names sheet 2 of table #12. A
sheet's SQL key is what `table_query` reads it by. `table_read` and
`table_write_cells` also take a `range` of cells by letter and number, in the
sheet's own order as the table shows it (`B7`, `B2:D10`, `C:C`, `3:5`), or a
reference naming one (`#12!B2:D10`, `#12/2!C:C`); `table_write_cells` then
takes `values`, rows in the range's shape. The answer still names each row by
its id. `project_read_entry` on a
table answers up to 200 rows of the sheet stored under its key, and the total.

`canvas_edit` adds, changes and removes a canvas's nodes and edges in one write.
It takes the version `canvas_read` answered and refuses a stale one.
`design_add_artboard` answers the `index.html` path an artboard is written at,
and `design_move_artboard` places one at a row and column.

The film tools and the `film` resource are offered while `films` is on in
[Features](../general/features.md). `film_add_shot` answers the `index.html`
path a shot's page is written at. `film_frames` draws the film in the window and
answers a picture: one frame at a time, or up to 16 frames across a shot on one
sheet, with why a shot did not draw. `film_add_sound` plays a file that is
already in the film's `sounds_path`. `film_read` lists the files you dropped into
the film, and the shots and sounds that use each.

`workspace_focus` answers the articles, boards and tables the window is showing, the focused one marked.

`mcp_servers` answers how each of [your servers](#servers-you-add) stands and
how many tools it has. `mcp_refresh` connects to them again and gives the
session calling it their tools as they are now, from its next message on.
`mcp_add` suggests a server: the Add MCP server dialog opens with its name and
URL, saying which agent suggested it, and nothing is added until you press
**Add**. An agent cannot sign in to a server, enter a key, or change, turn off
or remove one.

The browser tools drive the tabs in a project's right panel — the user's own
browser, signed in where they are — the [app pages](../working/apps.md) running
in tabs and in the project's sessions, and the web frames on a canvas and a
design's artboards. `browser_read`, `browser_inspect`, `browser_click` and
`browser_type` work by element numbers from the last read of the page.
`browser_evaluate`, `browser_click` and `browser_type` are offered only with
`agents_act`, and the rest only with `agents_read`; hosts in `agents_blocked`
are refused. See [`[browser]`](../reference/settings.md#browser). A tab's page exists only once its panel has been on screen.

Agents are also offered the `markdown`, `browser`, `canvas`, `design`, `film`
and `apps` resources. [What agents are told](./prompts.md) has their text, and the instructions that come with every prompt.

## Servers you add

**Settings › MCP** lists your own MCP servers and offers each one that is on to
the agents you run. **Add Server** there takes a server's name and its URL. The
server is added once it answers; one that does not leaves the form as you filled
it in, with why.

Where the server asks for a sign-in, the dialog opens its page in your browser
and carries on once you are back. Under **Advanced**:

- **Headers** go with every request to the server, such as an API key.
- **Client ID** is for a server that has you create a client for each app that
  signs in. The dialog asks for one where the server needs it. The redirect
  address to give the server is `http://127.0.0.1:7473/callback`.

Headers and sign-ins are sent over `https://` only, or to a server on this
computer. Both are kept in `~/.config/cydonia/mcp-tokens.json`, which only your
user account can read: a sign-in until **Sign Out** or until the server ends it,
headers until you change them.

Each row says how its server stands: how many tools it has, why it did not
connect, or that it needs you to sign in.

Cydonia connects to each server and agents reach it through Cydonia, so an agent
never holds a sign-in. A server that is a URL has one connection. One that is a
command runs once per project, in the project's directory, for all of that
project's sessions.

A session already open keeps up. When you add, change, turn on or off or remove a
server, or a server's tools change, Cydonia starts the session's agent again
before your next message and has it load the conversation, with the servers as
they are now. It never does in the middle of a turn. Where the agent cannot load
the conversation, the session says so and goes on with the servers it had; a new
session gets the change. An agent that cannot load conversations at all gets it
in new sessions only.

Agents get a server's tools, resources, prompts and completions, and the
progress of its calls. Its other notifications, its logs, sampling and
elicitation are not passed on. Tools a server keeps for its own
[MCP Apps](https://modelcontextprotocol.io/extensions/apps/overview) pages are
left out of what agents see.

### Pages in a session

A server that speaks [MCP Apps](https://modelcontextprotocol.io/extensions/apps/overview)
can give a tool a page. When an agent's call of that tool succeeds, the page is
drawn under the call in the session, showing its arguments and result. It takes
the app's light or dark colors. Every page is 480 points tall, and one that
holds more scrolls inside: move the pointer on it first, as scrolling the
session past a page leaves the page where it is.

Click the page's name to fold it, and again to open it. Where a turn drew
several, the last is open and the ones before it are folded, until you open or
fold them yourself. A folded page opens when it has a message waiting for you.

- A page reaches the web addresses it declares and no others. It cannot reach
  Cydonia, your files or another server's pages.
- It can call its own server's tools, but for those the server keeps for agents.
- A link in it opens in your browser.
- A message it wants to send waits under it: **Send** sends it to the agent as
  yours, **Dismiss** drops it.
- It can save its place and files — see
  [Its place and its files](../working/apps.md#its-place-and-its-files).
- What it says it shows goes to the agent with your next messages — see
  [An app and your agents](../working/apps.md#an-app-and-your-agents).

Each call's arguments and result are kept in a file beside the session's, under
`.cydonia/sessions/<session>.apps/`, so its pages are there when the session is
opened again. They are deleted with the session, and a fork has its own copy. The
page itself is fetched from the server, once for all the calls that show it, and
again when a new call is made or the server says it changed. A call that failed,
or whose arguments and result are over 1 MB together, has no page.

Six pages run at once across all your sessions, or as many as are on screen. The
one longest off screen stops first, and starts again when you come back to it
with the place it saved. One with a message waiting for you is not stopped.
While a page starts again, such as after you switch spaces, its last picture is
drawn in its place. Pictures are kept until you quit Cydonia, and are not
written to disk.

There are no pages on Linux: a call shows its result alone.

An agent that does not take MCP servers over HTTP starts the commands itself and
is not offered the URLs. A session in a terminal is offered Cydonia's own tools
and none of these servers. A session on another machine uses that machine's
`mcp.toml`.

A server that is a command, such as `npx some-server`, is added in `mcp.toml`
alone. Settings lists it, turns it off and removes it.

The list is `~/.config/cydonia/mcp.toml`, which the settings window rewrites
whole: fields survive the round trip, comments do not. A change made in the file
itself is read when a session starts, and on `mcp_refresh`.

```toml
[[servers]]
name = "my-server"
enabled = true
command = "npx"
args = ["some-mcp-server@1.2.0"]
# env = { KEY = "VALUE" }

[[servers]]
name = "remote-server"
enabled = true
url = "https://example.com/mcp"
# client_id = "..."
```

A server is enabled unless the file says otherwise.
