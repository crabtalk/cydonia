---
title: Cydonia
description: An open-source, native knowledge base for coding agents, written in Rust on GPUI.
---

Cydonia is an open-source, native knowledge base for coding agents. Open a
directory as a project, put any agent that speaks
[ACP](https://agentclientprotocol.com) to work in it, and watch several of them
work at once — each in its own session, each in a pane you can see.

What they produce stays: articles, boards, tables, canvases, designs and films
written into the project directory as files, not a chat log that scrolls away.

It runs on macOS, Linux and Windows, is written in Rust on GPUI, and has no
account and no sync.

## Running agents

- A **session** is one agent working in one project. ⌘N starts one, ⌥⌘N starts
  one on the next agent you have installed, and a session can work in any
  project Cydonia has open.
- **Panes, tabs and spaces** put several of those on screen at once, so a
  running agent is something you watch rather than something you poll.
- A **card** on a board, or a whole column of them, can be sent to a session
  you pick or to a new one, and spins an orb while an agent works on it.
- **Cydonia's own MCP tools** let an agent read and write the project's
  entries directly, which is how a turn ends as an artifact rather than as
  scrollback.
- **Your own MCP servers** are added once and offered to the agents you run, and
  their [apps](./working/apps.md) open in sessions and in tabs.

## What it leaves behind

Everything lands in `.cydonia/` inside the project, which carries its own
`.gitignore` — none of it is the project's source, and all of it is on your
disk.

- **Articles** — block-editor documents with covers, embeds, highlighted code
  and rich links.
- **Boards** — cards in columns or as a list, and the surface agents report
  their work on.
- **Tables** — rows you edit like a spreadsheet.
- **Canvases** — text, images, links and other entries laid out freely.
- **Designs** — live HTML artboards, reviewed at each device's size.
- **Films** — shots an agent writes as HTML pages, played in order.

## Where to start

- [Getting started](./general/getting-started.md) installs the app and gets an
  agent running in a project.
- [Sessions](./agents/sessions.md) and [Installing agents](./agents/install.md)
  are the agents themselves.
- [Running several agents](./agents/orchestration.md) is what the panes and the
  boards are for.
- [Settings](./reference/settings.md) is the reference for `settings.toml`.
