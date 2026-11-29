---
title: Features
description: The switches that decide what a project can hold, and what may run in it.
---

Each kind of entry but articles has a switch, in **Settings › Features** or in
`~/.config/cydonia/settings.toml`:

```toml
[features]
sessions = true          # agent conversations
article_threads = true   # a session under each article
boards = true            # cards in columns
canvases = true          # spatial layouts
designs = true           # live HTML artboards
tables = false           # structured records
```

| Feature | Default | What it gates |
| --- | --- | --- |
| `sessions` | on | Agent conversations, every agent this machine would run, and the MCP server |
| `article_threads` | on | A session under each article, asked about its passages; nothing of it shows while `sessions` is off |
| `boards` | on | [Boards](../working/boards.md): cards in columns or as a list |
| `canvases` | on | [Canvases](../working/canvases.md) in the sidebar and library, and canvas creation and import |
| `designs` | on | [Designs](../working/designs.md) and their artboards |
| `tables` | off | [Tables](../working/tables.md): structured records |

A session is the only thing that starts an agent, and an agent is a package
this machine downloads and runs. With `sessions` off, nothing runs — see
[Getting started](./getting-started.md).

Articles have no switch. Linux builds have no designs, and `designs` is off
there whatever the file says.

**Spaces in sidebar** is listed in the same section — see
[Panes, tabs and spaces](../working/spaces.md#spaces).

## Right panel

The right panel's tabs have switches of their own:

```toml
[features.panel]
review = true    # the working tree's changes
files = true     # the project's file tree
browser = true   # web pages
```

The terminal is always there. Linux builds have no browser, and `browser` is
off there whatever the file says.

Turning a feature off hides it. Nothing on disk is deleted, and turning it back
on shows what was there.
