# Cydonia for agents

Read this before changing anything. It holds the rules every change to this
repository follows, from a person or an agent. `CLAUDE.md` imports it.

Existing code does not follow every rule here yet: many doc comments argue for
their design. When the code around a change disagrees with this file, follow
this file, and never copy the divergence into new code.

# Pull requests

Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening one: what a pull
request needs, the checks to run before pushing, and how to run the app to
check a change.

# Docs and comments

Doc comments carry facts and invariants. They never argue that the design is
correct. The next reader, often an agent, takes a doc comment as the whole
truth: a rationalization written once becomes settled fact with nothing left to
contradict it.

- Two tests before a sentence goes in. Would it survive the limitation being
  lifted? "No injection support" survives; it just becomes false and gets
  deleted. "No injection support, because a fence already names the grammar"
  resists the lift by telling the reader it is unnecessary — cut that kind. And
  is the claim checkable against the code without being derivable from it?
  "Compiling this query costs milliseconds and the render loop calls it every
  frame" earns its place: you cannot recover it by reading the function. Scope
  opinions fail this test, and so does paraphrase.
- Never restate what the code says. A paraphrase goes stale the first time
  someone updates the code and not the comment, and a reader who trusts it will
  change working code to match.
- Docs say what code cannot: invariants a caller must uphold, costs that
  motivate a shape, behaviour at a boundary, facts about another system.
- State a boundary flat, with no reason attached.
- Never document a capability that does not exist. A gap is a `TODO` or an
  issue, not prose describing a feature.
- Design rationale and history ("this used to …", "so nothing was ever posted")
  go in the pull request, never in a comment.
- When a limitation is lifted, delete the doc that justified it rather than
  amending it.
- User docs under `docs/` describe what the app does, not why it was designed
  that way.

# Markdown

Markdown files in the repository (`*.md`, `docs/`) are hard-wrapped at 80
columns. Markdown that only GitHub shows — pull request bodies, issues, comments
— is not: one line per paragraph.

# Design

- Before adding an element, check what the surrounding structure already
  provides. Anything that repeats what another layer shows or does is a sign the
  layers are wrong.
- When a fix needs a second fix, or a correction lands on the same surface
  again, the shape is wrong, not the detail. Stop and name the structural
  problem, and what already owns each piece of information or behaviour, in the
  pull request.
- Use the established solution for a problem — the platform's API, the library's
  intended pattern — even when it is the larger change. Never a local
  workaround.
- Stored data is never migrated in place. Read old forms and normalize them on
  input.

# Duplication

- Before writing a helper, lookup or formatter, search the whole workspace for
  it — every crate — by behaviour (the format string, the match, the
  comparison), not only by name.
- When the owner of a type or concept lacks the method you need, add it to the
  owner, never inline at the call site.
- When the helper you need is private to another file, move it somewhere shared
  and widen its visibility. Never write a second copy.
- An operation more than one front end performs belongs in the layer they share.
- When you extract a shared piece, move every existing copy onto it in the same
  change.

# Rust

## Ownership

- Behaviour belongs to the type it acts on: a method, or an associated function
  when it produces the type. A free function is for logic no type owns, and
  lives in the module of the concept it serves. No `utils` or `helpers` modules.
- A conversion that maps to a std trait (`From`, `TryFrom`, `FromStr`,
  `Display`, `Deref`, …) implements the trait.
- Never wrap a field access or an inner method call — make the field `pub` or
  use `Deref`, unless the wrapper changes semantics.
- Plain functions and inherent methods over traits with one implementor; inline
  logic over helpers used once; flat modules over deep nesting. No generics or
  abstractions for future use.

## Imports

- One `use` per crate, nested by module (`use crate::{a::Foo, b::{c, Bar}};`).
  Normalize with `rustfmt +nightly --edition 2024 --config
  imports_granularity=Crate <files>`.
- No empty lines between `use` items; `mod` declarations after them.
- Never `super::` in imports — always `crate::`.
- Import types directly, and functions and consts by module: `use crate::codec;`
  then `codec::sha256_hex(…)`.

## Modules

- A module with submodules lives in `foo/mod.rs`, never `foo.rs` beside a `foo/`
  directory.
- Each file has one focused responsibility.
- A module is either public or a facade over a private module (`mod x; pub use
  x::{Foo, Bar};`), never both. Never `pub use m::*`.

## Tests and dependencies

- Tests live in a `tests/` directory beside `src/`, never in an inline
  `#[cfg(test)] mod tests`.
- Every dependency is declared in the root `[workspace.dependencies]` and
  inherited with `xxx.workspace = true`. Never a version in a member's
  `Cargo.toml`.
- A `[patch]` section pointing at a local checkout of bezel is never in a pull
  request. Never one pointing at a local checkout of zed.

## Constants

- Magic strings that carry meaning, or where a typo would fail silently, are
  `const`. Format strings and error messages stay inline.

# UI components

Three layers, from general to specific:

- **bezel-ui**: widgets that do not depend on Cydonia's model (row titles, group
  boxes, field labels, toggles, segmented controls, menu cards, popovers, modals
  and dialog cards, text styles). A missing generic widget is a card on the
  bezel DEV board, not a local copy.
- **`crates/gui/src/view/kit/`**: Cydonia pieces used by more than one screen:
  `add` (the "+ Add …" row a list ends with), `dialog` (bezel's dialog over the
  window, on its `ModalLayer`), `document` (the editor over an article's or a
  card's directory, with its pictures), `form` (labelled fields, and a grouped
  form's sections), `icon` (entry-kind marks), `labels` (the label picker: each
  view that hangs one holds a `Labels` and implements `LabelHost`), `layout`
  (the window layout picker, flat or floating, the track every row of tabs sits
  on in each, every tab's label with its `×`, and the sheet standing on a pane's
  foot), `entry_picker` (the popover that finds an entry and answers its link),
  `link` (links to entries, and the `@` list in `link::mention`), `menu` (the
  rows and triggers every view's `ContextMenu` is built from, `MenuHost` over
  the menu a view holds, and the window's own menu: the launch screen's), `new`
  (the "New …" choices), `orb` (the orb a turn in flight wears), `pager` (the
  dots under a run of pages or images), `picker` (the frame a picker draws over
  the window in: the palette's, and the folders `connect` opens in), `picture`
  (the limit on what decoded pictures hold: an `img` of a file is given
  `image_cache(&Decoded::of(cx))`), `rename` (the inline name field, and what it
  renames), `stamp` and `text` (formatters, and `CardTitle`), `status` (the mark
  a session's status stands in an icon slot as), `switch` (what an agent can be
  switched between: its mode and config options), `title` (the title row over a
  pane or the library: mark and name, then the view's tools), `watch` (the
  entities and focus handles a view draws from, observed), `web` (what every web
  view shares, the rows a size is picked from, `web::app`, an MCP App's page,
  `web::running`, the limit on pages running off screen, and `web::stills`, the
  last picture of each app's page, in memory alone).
- **`crates/gui/src/view/modals/`**: what goes over the window on its
  `ModalLayer`, raised from more than one screen: `agent` (an agent identity,
  new or kept), `confirm` (the delete question), `connect` (a remote project:
  the ssh target, ssh's password and 2FA prompts, then the folder it opens in),
  `disconnected` (a connected server the window lost, and its Reconnect),
  `mcp_server` (an MCP server added, changed or signed in to, over the settings
  window as well), `new_board`, `palette` (search and commands), `servers` (the
  saved servers: connected to, disconnected from, added or removed), `no_agent`
  (a session asked for with no agent installed), `session_mode` (GUI or
  Terminal, for a new session of an agent set to choose on creation), `team` (a
  team's icon, name and description, new or kept), `whats_new` (the latest
  release's notes, raised once per notes version; `release.rs` holds them and
  the version they are for).
- **`crates/gui/src/view/component/`**: feature pieces a screen hangs in itself
  (terminal, composer, transcript, browser, panels). Shared helpers do not go
  here.
- **Screens** (`crates/gui/src/view/*.rs` and their directories: `board/`,
  `article/`, `film/`, `library/`, `settings/`): compose the layers above.
  `view/window/` is the window around the panes (root, chrome, menu bar,
  history, the modal layer, `strip` for the window's tabs, `entry` for what the
  window does to an entry, `reach` for how a view acts on the window) and
  `view/pane/` the `Pane` entity in its module root (one per pane of what the
  window lays out, drawing its `Tab`), the `Tab` in `tab.rs`, both drawn
  `.cached(...)`, and what a tab carries (items, find, drawer, footer, its title
  row in `title`) and how panes are arranged. The window's strip
  (`model/workspace/tabs.rs`) holds a tab per entry and per space; under it, the
  entry in front as a layout of one pane, or the space in front's panes. The
  library stands in the launch view's place, under a title row as a pane does;
  the launch view under the window's band (`pane/header.rs`). A helper stays
  private to a screen only while that screen is its one user. Pieces shared by
  one screen's sections live in that screen's module root, as
  `view/settings/mod.rs` holds `Switch`, `labelled` and `group`.

Rules:

- Before writing a UI piece or a formatter, search bezel-ui, `view/kit/` and the
  screens for it.
- When a second screen needs a piece, move it to `view/kit/` in that change, and
  move every existing copy onto it in the same change.
- Never rebuild by hand what a `view/kit/` or bezel-ui piece does. If it lacks
  an option, add the option.
- Anything over the whole window is a modal: its own entity in `view/modals/`
  (`Focusable`, `EventEmitter<DismissEvent>`, `Render`, drawing its own scrim),
  shown with `Cydonia::toggle_modal` and closed by emitting `DismissEvent`.
  Never an `Option` field on `Cydonia` drawn by its `render`.

# Scrolling

- One wheel or trackpad gesture moves one axis. A canvas, which pans, is the
  one surface a gesture moves on both.
- A scroller is bezel-ui's `scroll::pane`, given its axes, never a bare
  `overflow_*_scroll()`.
- gpui locks a gesture to one axis inside a `div` scroller alone:
  `gpui::list` takes every vertical delta it is given. Where a `gpui::list`
  scrolls down and other elements scroll sideways (the table's sheet, a
  board's lanes), those elements clip (`overflow_x_hidden`) and track one
  `ScrollHandle`, and bezel-ui's `scroll::take_sideways`, laid over the
  surface, is its only writer.
- The bezel-gpui fork is not changed for scrolling.

# Entities and drawing

- What more than one view draws is an entity in the model: a board is an
  `Entity<Board>` on its `Project` (`HeldBoard`), a session an
  `Entity<ChatSession>` (`HeldSession`), an open article's text an
  `Entity<Document>` on its `Article`. A write updates that entity and
  notifies it, not the `Workspace`. The `Workspace` notifies for what the
  sidebar and the library list: an entry made, deleted, renamed, archived or
  labelled.
- A session is the runtime's (`crates/runtime`, no GPUI): its state, its agent
  process and every change to it. A change is a `protocol::sessions` call
  through `model::host::Host::call`, which hands the events it made to the
  session's `ChatSession`. A `ChatSession` changes only by applying those events
  with `protocol::session::State::apply`; what it holds beyond the state is for
  drawing. A transcript is left on disk until `load_history` reads it, which
  `SessionView` asks for when it is made. The runtime writes its files on its
  own thread, a save adding what changed since the last to the session's
  `.jsonl`, and `Host` polls it when its `waker` is notified. A session's record
  and its preferences are the runtime's: `delete` removes both. So are the
  project's defaults for an agent, which `set_mode` and `set_config` keep for a
  session that takes no identity's choices.
- Agent identities are the runtime's (`runtime::agents`), behind
  `protocol::agents::Handler`: held in memory, written to their machine's
  config directory, and announced whole as a `Roster`, with the programs they
  can run on. A change to one renumbers its sessions by its handle and puts its
  choices on those running its program; a mode or config option picked in one
  of those is the identity's. Their teams are the runtime's too, held in
  memory, written to `teams.toml` and announced in the `Roster`; an identity
  removed leaves its team there. The `Workspace` holds each machine's `Roster`
  as last announced (`Workspace::roster`) and changes an identity or a team
  only through `Workspace::call`. Which teams are folded, and the order of the
  identities in none, are the window's.
- Every call the window makes on the runtime is a request of one of its
  services, made with `Host::call` (`Workspace::call` where the workspace
  applies the events it made) or, for one answered later with a ticket,
  `Host::ask`. Its answer arrives on a task; the caller carries on from it
  with `host::Answered`, never from a value returned in place. A call made
  while drawing is `Host::call_soon`. `Host::local` runs what no service
  carries on this machine's runtime: its settings, the agents' offers, apps,
  the tools and the session state a window shows.
- `Host::call` updates the `ChatSession` of every session its call changed. It
  is never called while one of those is being updated.
- Which projects are open, their stores, the numbers their entries are given
  and the labels they carry are the runtime's, behind
  `protocol::projects::Handler`. The `Workspace` makes those calls through
  `Workspace::call` and builds, drops and labels its `Project`s from
  the events they make, and from those a poll leaves (`Host::on_projects`).
  Opening a project holds its filed
  sessions, idle, on the desktop and on `cydonia-server` alike. Each of
  those, and a session the runtime opens for the MCP tools on the agent it
  picks, is announced as `project::Event::SessionHeld`, and the window shows
  it in its project; a terminal run's start answers once a window has run
  it.
- The window names a project by its machine and path (`project::ProjectIds`,
  `project::Machine`) and a session by its machine and id
  (`session::SessionId`). Where an entry is under its project's directory is
  `artifact::project::Root`'s, on the project's machine. `state.toml` and the
  spaces keep nothing of a project on another machine.
- The runtime watches each open project's `.cydonia/` (`runtime::watch`), on
  the desktop and on `cydonia-server` alike, and reads the articles, boards,
  canvases, designs and films a change there names again on its writer. Each run
  of changes is announced as `project::Event::Changed`, on which the window
  reads its tables again.
- Search across the open projects' entries is the runtime's
  (`runtime::search`): the window asks `projects::Handler::search` with
  `Host::ask` and it answers from the lookups thread with the
  `project::Event::Found` carrying its ticket; the MCP tools search on the
  calling thread through `rail::search`. Boards, canvases, designs, films
  and the articles a window holds open are searched as the runtime holds them,
  everything else, sessions included, off disk.
- Token usage is the runtime's (`runtime::usage`): the Claude Code and Codex
  logs and each project's index of them in its `state.db`. The window asks
  `projects::Handler::usage` with `Host::ask` and it answers from the lookups
  thread with the `project::Event::Usage` carrying its ticket. The activity
  heatmap is counted from what the window holds, and costs from the window's
  price list.
- Tables are the runtime's, behind `protocol::tables::Handler`, answered by
  `runtime::tables::Tables` (`Runtime::tables`): their SQLite stores, one per
  project, every edit and their exports. The window lists a project's tables
  with `list_tables` as it opens and with `fetch_tables`, answered by a
  `Listed` event from the tables thread, after. A table's sheets are
  tables of the store of their own, but for the one stored under the table's
  key, and `_cydonia_table_sheets` holds their ids, names and order. A
  `model::table::Table` holds the record of a table or of one of its sheets and
  its rows read so far, from the first, at one revision. Reading further
  continues from the last row at that revision, or reloads the page if the
  revision has changed. A `HeldTable` holds the table's and one per sheet stored
  under a key of its own, and a `TableView` shows one of them. A page is read
  with `read_page` and continued with `read_more`, asked with `Host::ask` and
  answered by a `Paged` or `Continued` event from the runtime's tables thread.
  The table view's edits are `table::Write`s queued on the `Table` by
  `Workspace::write_table` and asked one at a time with `write_table`, made on
  the tables thread and answered by their `Written` (or `Refused`), which
  carries the revisions the write moved the store between. A queued write drawn
  from a revision the window's own writes alone moved the store from is made at
  the one they left; any other writer between them refuses it. The `Written`
  asks for the rows held again, and the view carries what it drew from those
  revisions onto the page read at the last one. The cells, rows and column
  widths a queued write puts in the table are drawn from when it is queued until
  a page asked after its answer lands, and are dropped once it fails. Renaming
  and archiving a table are such writes too. The `Workspace` applies the tables'
  other events with the projects' (`Workspace::take_events`). The MCP table
  tools' calls, reads and writes alike, run on the tables thread.
- Boards and their cards are the runtime's, behind
  `protocol::boards::Handler`, answered by `runtime::boards::Boards`
  (`Runtime::boards`) over a `runtime::shelves::Shelves`. Every write to a
  board or a card, its labels included, is such a call, which the `Workspace`
  makes through `Workspace::call`; a `HeldBoard` changes only on the
  `protocol::board::Event`s they make, and on those a poll leaves. The runtime
  saves boards on its writer, and a save over another writer's makes its edit
  again on the board as disk holds it, arriving as an event. An edit that does
  not apply there, a card's draft over another writer's text among them, is
  dropped and arrives as `board::Event::Refused`, which the window shows. A
  card's pictures and the project's shared assets are files the window reads.
- Articles are the runtime's, behind `protocol::articles::Handler`, answered
  by `runtime::articles::Articles` (`Runtime::articles`) over a
  `runtime::shelves::Shelves`: their markdown, comments, properties, covers
  and moves. Every write is such a call; an `Article` changes on the
  `protocol::article::Event`s they make. The live text of an open article is
  its `Document`, where typing never waits on the runtime: the window sends
  each edit the document makes (`edit`, numbered by revision), the runtime
  keeps its copy in step and writes the file on its writer once edits pause
  (`runtime::articles::PAUSE`). Another writer's change to an open article is
  made in the document as an edit of its own: an agent's through the window's
  `editors` service, one on disk as `article::Event::Edited`, or, where it
  does not apply over edits not yet written, `Diverged`, which waits for the
  window's reload or keep. With no window holding the article open, the
  runtime writes it itself. The window reads an article's markdown with
  `fetch`, never `read`: the runtime reads it on its writer, after that
  article's pending writes, and answers with the `article::Event::Fetched`
  carrying the ticket the `Article` asked with. The workspace hands it to the
  `Article`, whose preview and passages are empty until it lands, and which
  makes its `Document` of it where it is opening. Its `open` carries the
  markdown fetched; a change on disk since arrives as another writer's.
- What a project's directory holds beyond `.cydonia/` is the runtime's to
  read, behind `protocol::files::Handler`: a repository's status and a
  change's patch (`runtime::git`), a file tree, the skills the agents read and
  their switches, which it writes on its writer. Each read runs on the
  runtime's files thread and answers with the `protocol::file::Event`
  carrying its ticket; the window asks the project's machine with `Host::ask`
  and awaits the answer. A watch on a directory (`watch`, `unwatch`) reports what changes under it,
  outside `.cydonia/`, as `Changed`; `Host` hands it to that directory's
  `model::watch::directory::Directory`, which the right panel observes. A
  file of another machine's project is read with `read` and saved with
  `write` (`model::file::File`, the panel's `FileView`); a canvas web frame
  of one is loaded on `cydonia-file://`, each request a `read`. The diff's
  highlighting, and a file of this machine's project the window opens and its
  watch, are the window's.
- Canvases and designs are the runtime's, behind `protocol::canvases::Handler`
  and `protocol::designs::Handler`, answered by `runtime::canvases::Canvases`
  and `runtime::designs::Designs` (`Runtime::canvases`, `Runtime::designs`)
  over one `runtime::shelves::Shelves` each. Every write, labels included, is
  such a call; a `model::canvas::Canvas` and a `HeldDesign` change on the
  `protocol::canvas::Event`s and `protocol::design::Event`s they make. The
  runtime saves them on its writer, and imports a canvas there, answering
  with the `canvas::Event::Imported` carrying the call's ticket, which the
  window awaits through `Host::ask`. Over another writer's save, a canvas
  document saved whole is refused (`canvas::Event::Refused`) and waits for the
  window's reload or keep; every other write is made again on the entry as
  disk holds it. An artboard's revisions are read for the designs the window
  shows (`load_revisions`, `reload`). The canvas view, the artboards' pages
  and the exports rendered through them are the window's; the MCP tools reach
  a rendered artboard through the window's `artboards` service.
- Films are the runtime's, behind `protocol::films::Handler`, answered by
  `runtime::films::Films` (`Runtime::films`) over a `runtime::shelves::Shelves`.
  Every write is such a call, made again over another writer's save, and a
  `HeldFilm` changes on the `protocol::film::Event`s they make. A shot's
  revision covers its page's files, and is read for the films the window shows
  (`load_revisions`, `reload`). A shot is drawn by `view::film::reel::Reel`: one
  web view on `cydonia-film://film/`, whose own page, `host.html`, sets each
  shot's animations to a time and calls its `seek`. The shots' files are read
  from the project's machine with `Host::read`, each request a read. The page
  draws the captions and mixes the sounds as well, by one `schedule`: played on
  an `AudioContext`, whose clock the film then follows, and rendered in
  stretches by `Reel::mix` for an export. A sound's file is in the film's
  `sounds/`, and `Film::sounds_revision` covers them all. A picture or a
  recording brought into the film is in its `media/`; a shot loads a copy in its
  own directory. `Film::files` lists what is in both, read with the revisions,
  each with the shots holding a copy, matched by content. Files dropped on a
  film are copied in by the window (`Workspace::add_film_files`,
  `fs::Project::add_film_file`), on this machine alone. The MCP tools reach a
  film's frames through the window's `frames` service, which draws them on a
  `Reel` of its own. An export (`view::film::export`) draws every
  frame on another and hands each, with the sound ahead of it, to a
  `model::movie::Movie`, which writes the MP4 on its own thread with the
  system's encoder (`movie::Encoder`), on macOS and Windows alone. The
  exports under way are the `Exports` global's, by film, and outlive the film's
  tab, which leaving a space or closing drops. A film's page that is pictured
  and not looked at is off screen (`WebView::set_offscreen`) and in no view; an
  artboard's is drawn by the window through `Cydonia::host_page`. What an agent
  makes of a shot the user has seen is its `next` take, which plays only beside
  the old one until `choose_take` settles it. What is selected in a film
  (`FilmView::selection`) goes with each prompt, which the runtime asks the
  window for with `focus::Request::selected`.
- What only a window can do is a window service in `cydonia-protocol`
  (`browser`, `artboards`, `frames`, `terminals`, `focus`, `editors`, `servers`)
  the window answers and the runtime calls through `runtime::windows::Windows`:
  the call goes to the attached controller serving it that was active most
  recently, and is refused where none does. The window serves one with
  `Host::serve`, to this machine's runtime and to each connected machine's
  (`model::machines::SERVES`, all but `servers`), and answers on its own thread
  with the machine that called.
- A terminal's process runs where `model::terminal::Place` says for its
  machine: in a PTY on this computer, holding the program itself or, for a
  machine over ssh, an `ssh` through that machine's ControlMaster
  (`cupola::client::ssh::Control`).
- What a session runs in, an agent process or a window's terminal, is the
  runtime's `sessions::Run`. The window running a terminal says how its process
  stands (`session::Standing`) and never archives or deletes the session for it;
  the runtime decides what that does (`Runtime::terminal_stands`).
- The MCP tools reach the runtime through the one `mcp::rail` hand
  `Runtime::serve_tools` installs, on the desktop and on `cydonia-server` alike;
  the article, board, canvas, design and film tools work the runtime's entries
  through `rail::articles`, `rail::boards`, `rail::canvases`, `rail::designs`
  and `rail::films`, on the calling thread, and an agent's change to an
  article's markdown is a `rail::Request::Article`. MCP's settings (`[mcp]`, the
  agents' switches in `[browser]`) are the runtime's, read from its machine's
  `settings.toml`; the settings screen changes them with `Runtime::set_mcp`.
- The user's own MCP servers are the runtime's (`runtime::gateway`), read from
  its machine's `mcp.toml`: one `Link` to each, with its sign-in, shared by
  every session and closed with the runtime. Their sign-ins and headers are in
  `mcp-tokens.json` (`gateway::vault`), never in `mcp.toml`. An agent that takes
  MCP over HTTP is given an address of the gateway's, never the server's.
- An MCP App's page is fetched, and its requests answered, by the runtime on the
  session's machine, behind `protocol::apps::Handler` (`runtime::apps`), asked
  with `Host::ask`. The gateway hands a finished call whose tool has a page to
  the session that made it as `session::Event::AppCalled`. The page is drawn by
  `kit::web::app::AppFrame`, the one place an app's HTML runs.
- An agent running on servers or tools that have changed since
  (`acp::Session::offered` against `Gateway::offered`), or whose session asked
  for them again, is started again before its session's next prompt
  (`Runtime::prompt`), loading the conversation; the one before is kept
  (`Held::aside`) until it has, and goes on where it cannot. An agent adds no
  server: `mcp_add` is the window's `servers` service, which raises the dialog.
- An MCP server that has pages is an app, and which there are is the runtime's:
  noted by the gateway from each listing of a server's tools (`page::screens`),
  kept in `mcp-apps.json` with what each page last answered, and announced whole
  as `app::Event::Listed`. Naming them connects to no server. The `Workspace`
  holds this machine's (`Workspace::served`), each page with an `Entity<Run>`
  its tabs observe. A page is named by the tool that opens it. One the server
  marks for the user (`Screen::direct`) is opened by calling that tool
  (`Run::open`, `Run::reopen`) on the user's own action, or for a tab showing
  one they opened once its server says it changed (`app::Event::Changed`,
  `Run::renew`); a tab restored shows what was kept (`Run::recall`). Any other
  is an agent's alone to open. The palette lists the ones for the user
  (`Cydonia::app_commands`); neither the sidebar nor the library lists an app.
- What an app's page saves of its place (`ui/set-view-state`) is the runtime's
  (`gateway::Place`): a file for each call under `app-places/`, by the call's
  session, or for a tab's page by the call it shows. It goes with the session,
  the server or the next opening of the page, and is given to that page alone:
  never to an agent or the server. The `AppFrame` makes one save at a time.
- The browser tools reach an app's page by its `AppFrame::id`, through the
  window's `browser` service. A web view evaluates in its main frame alone, and
  the app's page is a frame in it: a script goes through `app.run` in
  `host.html` to `guest.js`, which also reports the page's console.
- A session holds an app's call without what it was made with and answered
  (`AppCall::data`): the runtime writes that to a file of its own
  (`Project::save_app_data`), and the `AppFrame` asks for it with
  `apps::Handler::data` when it starts. A session filed before that holds it. An
  app's HTML is never in a session: the window holds one copy of each page
  (`model::pages::Pages`), and `web::running` stops the pages off screen,
  canvases' among them, past the most that run at once.
- What an app's page last said it shows is its `AppFrame`'s, in the window. The
  runtime asks for it with each prompt (`focus::Request::pages`) and gives it to
  the agent as the page's words. A page's message goes to the session it is in,
  or from a tab to the agent picked there (`Workspace::message`), once the user
  sends it.
- A view observes every entity it draws from: `cx.observe` when it is made, or
  `kit::watch::Watch` where which entity it draws can change.
- A piece drawn inside another view from an entity that view does not observe is
  a view of its own, kept by `window.use_keyed_state` and observing its source
  (`board::embed::CardEmbed`, a session excerpt's `SessionView`).
- The sidebar (`sidebar::Sidebar`) and the library (`library::Library`) are
  entities drawn `.cached(...)`. The window hands the sidebar what it shows
  (`sidebar::Lit`) as that changes; the applied search is one `Entity<Search>`
  the window, the sidebar and the panes' find read.
- A view owns its menus and its fields: its own `ContextMenu`, its own rename
  field, its own label picker. The window's is the launch screen's alone. The
  rows of an entry's menu are built once, by `Cydonia::entry_rows`, for the
  `entry::Host` asking.
- `Strip`, `Pane`, `Tab`, `Sidebar`, `Library` and a pane's `SessionView` are
  drawn `.cached(...)`. A cached view draws again only when it or a view inside
  it notifies. Notifying an entity it read in `render` does not redraw it,
  `window.request_animation_frame()` redraws only the view calling it, and
  `window.refresh()` is never how a change gets on screen.
- A tab's content is one item view per entry, made the first time the tab shows
  it and kept on the `Tab` (`BoardView`, `ArticleView`, `SessionView`,
  `TableView`). What belongs to one pane (scroll, selection, the open card,
  find) is on the item; the content is the model entity it observes.
- An article open in two panes is one `bezel::editor::Document` with one
  `Editor` per pane (`Editor::for_document`). Undo history and anchors are the
  document's; the selection and the typing run are the editor's.
- Find reaches an item through `pane::find::Searchable`, pushed by the tab.
- Whether the focus is inside a view, read while it draws, is its
  `kit::watch::FocusWatch::within`. `FocusHandle::contains_focused` answers
  from the frame before, and is for event handlers alone.
- Updating an entity while it is already being updated panics. A view that acts
  on the window implements `window::reach::InWindow` and goes through
  `defer_window`, and through `InWindow::through` for the window's rows in its
  own menu.
- What the sidebar lists, and in what order, is `sidebar::List`; where a row is,
  what it names and what it is called are methods on `sidebar::Row`.

# Code layout

- Module-level `const` and `static` items go in one block at the top of the
  file, after the `use` lines.
- A file under `view/` belongs to the module that owns it: a piece of one screen
  in that screen's directory, a piece of the window in `view/window/`, of every
  pane in `view/pane/`. Never add a flat sibling to `view/`.
- A concept passed around as `&str` or `&Path` gets a type, and its functions
  become that type's methods (`keymap::Chord`, `update::Version`,
  `mention::Query`, `cover::Seed`). When the type is another crate's, the
  methods go on an extension trait (`kit::text::CardTitle`).
- One interface with an implementation per platform or per build is a trait, one
  struct per implementation, and a type alias naming this build's
  (`update::Platform`, `spaces::Store`, `disk::Files`, `external::Desktop`).
  Never write the same function twice behind `cfg`.
- `model/` never imports from `view/`.
