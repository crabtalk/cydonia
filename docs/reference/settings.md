---
title: Settings
description: Every key in settings.toml, and what it does.
---

`~/.config/cydonia/settings.toml` is written with defaults on first run and read
on launch. Everything in it has a control in **Settings** (⌘,); editing the file
by hand is supported, and never required.

`state.toml` beside it is bookkeeping — which projects were open, where the
panels were left. Preferences worth carrying to another machine are in
`settings.toml`; the rest is not.

## Document keys

These come first in the file: a bare key written after a table would belong to
that table.

| Key | Default | What it is |
| --- | --- | --- |
| `watch_bounce` | — | How long a project's `.cydonia/` must go quiet before the watch re-reads it, in milliseconds |
| `auto_update` | `true` | Whether Cydonia looks for a new release on its own |
| `notify_turns` | `true` | Whether a turn finishing, or an agent asking for permission, in the background is posted to the system |
| `download_web_images` | `true` | Whether a pasted picture link is downloaded into the article's `assets/` |
| `paste_images_in_source` | `true` | Whether a picture pasted in the Markdown source goes in as an image line |
| `drawer_composer` | `true` | Whether a session opened in a drawer carries a composer to reply in |
| `developer_mode` | `false` | Whether apps loaded from a folder are listed, built and run; off, only installed apps are |

`auto_update` switches the looking and the fetching, not the swap: a staged
release waits until a restart is asked for. Off is an app that reaches the
network for a version only when the menu item is picked.

`watch_bounce` is clamped on the way in — the ends of the range are what a hand
cannot reach past.

## `[appearance]`

| Key | Default | What it is |
| --- | --- | --- |
| `mode` | system | Light, dark, or whatever the OS is doing |
| `cursor_blink` | `true` | Off holds the caret lit |
| `text_size` | 13 | The body size the type ladder is scaled against, in points, clamped to 11–17 |
| `article_font_size` | unset | Unset keeps articles following the interface size |
| `mono_font_size` | 13 | Terminals, file source and previews, in points, clamped to 8–40; reads a pre-merge `terminal_font_size` |
| `ui_font` | unset | The family the interface is set in; unset is the system UI font |
| `article_font` | unset | The family articles and transcripts are set in; unset follows `ui_font` |
| `mono_font` | unset | The family terminals, code and file source are set in; unset is the system monospace face |
| `theme` | unset | The bundled theme each appearance is painted in: `{ light = "…", dark = "…" }`, or one name for both |
| `hue` | `0.0` | The greys' oklch hue, in degrees; not applied to an appearance `theme` paints |
| `chroma` | `0.0` | How much of that hue they carry; zero is the shipped neutral |
| `vibrancy` | the theme's | How opaque the tint over the translucent window is, clamped to 0.5–0.95 |
| `blur` | the theme's | How far the desktop behind the window is blurred, clamped to 0–120 |
| `floating` | `true` | Draw what is open on a card over the window's chrome rather than flush with it |
| `content_opacity` | thinnest | How much of the chrome that card covers |
| `wide_pages` | `false` | How wide a page with nothing of its own to say is set |
| `outline` | `true` | Whether an article offers its floating outline button |
| `comments` | `full` | How an article's margin shows its comments: `full` beside each line, or `minimal` marks |
| `board_view` | `list` | How a new board is laid out, `list` or `lanes`; every board then carries its own answer |
| `indent_project_rows` | `true` | Indent sidebar items under project and space headings |
| `extended_sidebar` | `false` | Sidebar rows of three lines: the name, a preview, and the labels with when the entry was touched |
| `spaces_in_sidebar` | `false` | **Spaces in sidebar** — see [Panes, tabs and spaces](../working/spaces.md#spaces) |
| `settings_sidebar_fits` | `false` | Size the settings window's section list to its widest row |
| `traffic_lights` | `false` | Off macOS, draw the window buttons as macOS traffic lights on the left |
| `scrollbars` | `scrolling` | `scrolling`, `always` or `never` |
| `sidebar_scrollbars` | `never` | The same three |
| `wrap_code` | `false` | Whether a long line wraps inside a code block rather than scrolling |
| `highlight` | `yellow` | The colour behind `==text==` |
| `selection` | unset | The colour behind selected text; unset is the palette's |
| `search` | unset | The colour behind the current find match, the others at half strength; unset is the accent |
| `comment_color` | unset | The colour behind commented words and their margin marks |
| `caret` | unset | The caret's colour; unset is the palette's |
| `caret_shape` | `bar` | `bar`, `block` or `underline` |
| `caret_height` | `line` | How tall a block caret stands: `line` for the line, `text` for the text |
| `hollow_caret` | `true` | Show a block caret outlined while its window is inactive; off, it does not show |
| `terminal_caret` | `true` | Terminals draw this caret's shape and blink, not the shape the program asks for |

A colour is a preset name — `red`, `orange`, `yellow`, `green`, `mint`, `teal`, `cyan`, `blue`, `indigo`, `purple`, `pink` or `brown`, each following light and dark — or `#rrggbb`. A value that is neither reads as that key's default.

A size out of range paints an interface nobody can read the settings window to
fix, so hand-edited sizes are clamped before layout sees them.

## `[features]`

```toml
[features]
sessions = true
article_threads = true
boards = true
canvases = true
designs = true   # no effect on Linux
tables = false

[features.panel]
review = true
files = true
browser = true   # no effect on Linux
```

See [Features](../general/features.md).

## `[mcp]`

```toml
[mcp]
serve = true
write = false
delete = false
```

See [MCP](../agents/mcp.md).

## `[browser]`

| Key | Default | What it is |
| --- | --- | --- |
| `home` | `https://duckduckgo.com` | What a new tab opens on |
| `search` | DuckDuckGo | Where a search from the address field goes; `%s` is the query |
| `agents_read` | `true` | Offer agents the browser tools that read pages |
| `agents_act` | `true` | Offer agents the browser tools that click and type; needs `agents_read` |
| `agents_blocked` | `[]` | Hosts agents may not read or act on, subdomains included |
| `keep_signed_in` | `true` | Keep cookies and storage across restarts; off builds each page in memory |

The browser tools are offered only while `[features.panel] browser` is on, and never on Linux. `agents_blocked` is checked against the tab's address when a call arrives.

## `[open_with]`

```toml
[open_with.files]
app = "/Applications/Zed.app"
hidden = ["/Applications/TextEdit.app"]

[open_with.pictures]
app = "/Applications/Preview.app"
```

What the file view's Open button, and a picture's, open in outside the app.
`app` is the one the main button uses, unset being the system's default;
`hidden` are the applications left out of its `▾` menu.

## `[article_session]`

The agent, mode and options an article's session opens with. It is written when
you pick them on an article's composer before its first send.

## `[shortcuts]`

```toml
[shortcuts]
emacs = false
new_article = "cmd-shift-n"
activate = "alt-space"
```

`emacs = true` adds ⌥B/⌥F word movement and ⌥D word deletion. Every other key is
a command name and the chord it answers to. An unknown command name is kept, so
a file edited by hand is not rewritten under you. See [Keyboard](./keyboard.md).

## `[[agents]]`

```toml
[[agents]]
name = "my-agent"
command = "path/to/agent"
args = ["--acp"]
# env = { KEY = "VALUE" }
```

See [Installing agents](../agents/install.md).

`[trusted_agents]` records, by registry id, the agents you agreed to install and
the source you agreed to. An agent whose package or download host has changed
since is asked about again.
