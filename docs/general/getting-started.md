---
title: Getting started
description: Install Cydonia, open a project, and get an agent working in it.
---

## Install

Download the build for your system from [cydonia.sh](https://cydonia.sh) or
[GitHub releases](https://github.com/crabtalk/cydonia/releases), or build it
from crates.io:

```sh
cargo install cydonia
cydonia
```

Cydonia runs on macOS, Linux and Windows. It asks for no account. Linux builds
have no browser, no designs and no films.

## Browser data

The browser keeps cookies, storage and cache in the system's own web store
(WebKit on macOS, WebView2 on Windows). With **Settings › Browser › Keep signed
in** off, each page keeps them in memory alone. On macOS, **Clear data** there
closes the tabs and removes what the store holds.

## Open a project

**File › Open Project…** (⌘O) picks a directory — a repository, or anything
else you want an agent working in. Cydonia creates `.cydonia/` inside it the
first time something is written, and that directory carries a `.gitignore`:
none of what Cydonia writes there is your project's source.

Several projects can be open at once. A project holds articles, boards,
canvases, designs, films and tables; sessions are listed under the agent that
ran them.

## Sessions

Sessions are on in a fresh install. Turning `sessions` off in **Settings ›
Features** (⌘,) stops every agent this machine would run, and the MCP server
with them. See [Features](./features.md).

## Install an agent

**Settings › Agents** lists the [supported agents](../agents/install.md), with
the rest of the ACP registry under **More ACP agents**; installing one unpacks
it under `~/.local/share/` and writes it into `settings.toml`. An agent you
already have can be named there yourself:

```toml
[[agents]]
name = "my-agent"
command = "path/to/agent"
args = ["--acp"]
```

See [Installing agents](./../agents/install.md).

## Put it to work

Make an agent under **Agents** in the sidebar: a name, the program it runs and
the project it works in. **+** on its row starts a session there, and ⌘N starts
another as the agent in front. Type what you want done. See
[Sessions](./../agents/sessions.md#agents).

While it works, its edits land in the window you are already looking at. When
the turn finishes with Cydonia in the background, the system says so.

From here:

- [Running several agents](./../agents/orchestration.md) — more than one at
  once, and the board that tracks them.
- [Articles](./../working/articles.md) — what an agent writes into, and what
  you write yourself.
