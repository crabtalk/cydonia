---
title: What agents are told
description: The text Cydonia hands an agent alongside your prompt and over MCP, word for word.
---

Cydonia tells an agent about itself in three places. Everything below is the text the agent receives, rendered from the same files the app is built from.

## With every prompt

Each prompt you send a session carries a context block, `cydonia://session/context`, after your own text. It is rebuilt every turn, so it is current for the project and for what is on screen. It is put together from:

1. The workspace introduction.
2. `Current project:` and the project's directory.
3. The artifact rules and the resource catalog, when the MCP server is reachable. When it is not, a line telling the agent the tools and references cannot be loaded.
4. `On screen in cydonia:` and the entries open in the window, when there are any.

| Part | Covers | Source |
| --- | --- | --- |
| Workspace introduction | What Cydonia is, and reading resources before Cydonia formats | [`workspace.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/instructions/workspace.md) |
| Artifact rules | Entries and how to name them, files under `.cydonia/`, where to check out git worktrees, messaging agents, cards you work on | [`artifacts.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/instructions/artifacts.md) |

## As MCP server instructions

An MCP client connecting to Cydonia's [server](./mcp.md) receives the workspace introduction, a line on which project the tools act in, the artifact rules and the resource catalog as the server's instructions. Clients differ in whether and where they show these to the model.

## As MCP resources

The catalog lists these by name and description; an agent reads one through `resources/read` when its task needs it. `browser` leaves the catalog while the browser tools are switched off, and `film` while films are.

Each one is also a skill of one file under the MCP skills extension (`io.modelcontextprotocol/skills`): a client on MCP 2026-07-28 that supports it finds them through `skills/list` and `skills/get`, with each file's SHA-256 digest, and loads one when its task needs it. Claude Code names them `cydonia:markdown`, `cydonia:browser` and so on. A resource read at its old `cydonia://resources/<name>` address is still answered.

| Resource | Covers | Source |
| --- | --- | --- |
| `skill://markdown/SKILL.md` | Article Markdown, pictures, covers and links to entries | [`markdown.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/resources/markdown.md) |
| `skill://browser/SKILL.md` | Driving the in-app browser | [`browser.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/resources/browser.md) |
| `skill://canvas/SKILL.md` | Canvas nodes and edges, and editing them | [`canvas.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/resources/canvas.md) |
| `skill://design/SKILL.md` | Creating, checking and revising design artboards | [`design.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/resources/design.md) |
| `skill://film/SKILL.md` | Making, checking and revising a film from HTML shots | [`film.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/resources/film.md) |
| `skill://apps/SKILL.md` | Building an MCP App and adding it to Cydonia | [`apps.md`](https://github.com/crabtalk/cydonia/blob/main/crates/prompts/resources/apps.md) |
