---
title: Apps
description: Programs that run in a view of their own, from your MCP servers or a folder.
---

An app draws a view of its own in Cydonia. It belongs to no project: it has no
`#N`, and is listed under **Apps** in the sidebar and in the library's Apps tab.

## From your MCP servers

An [MCP server you add](../agents/mcp.md#servers-you-add) can offer pages to
open by hand: tools it marks with the `global` entrypoint of
[MCP Apps](https://modelcontextprotocol.io/extensions/apps/overview). Each is
listed with its server's name.

Opening one calls the tool with no arguments and shows its page in a tab, with
no agent. **Open again** in its menu calls the tool once more. Only you open an
app: a page, a server or an agent cannot.

After a restart, a tab shows its app with what the tool answered last, without
calling it again; the page itself is fetched, and can call its server's tools as
it did. Signing out of the server, changing it or removing it forgets that
answer. An app with none kept shows an **Open** button.

The list is what each server offered when Cydonia last asked it for its tools:
in **Settings › MCP**, when a session starts and when an app opens. An app is
gone from the list, and its tabs close, once its server stops offering it or is
turned off. Apps of a server on another machine are not listed. None of these, nor
the ones you build, are shown on Linux.

A page in a tab is held to the same limits as [one in a
session](../agents/mcp.md#pages-in-a-session), and has no session to send
messages to.

## Building one

An app you write is a [CrabTalk](https://crabtalk.ai) service whose tools open
pages. It takes the `crab` command, 0.2.4 or newer, and `npm`:

```sh
crab new tally --ui vanilla
npm install --prefix tally/ui
```

**File › Load App from Folder…** takes the folder holding its `crab.toml`, and
lists the app marked Local. Opening it runs

```sh
crab --context node deploy <folder>
```

which builds it and has CrabTalk's local node serve it, starting the node where
it is not running. The app opens at its first tool with `query`, `ui` and no
required argument.

From then on, saving a file in the folder builds it again and reloads it in its
open tabs, calling that tool again. A build error shows in the tab, with **Build
again**. The built pages, `target/`, `node_modules/` and hidden directories are
not watched, nor is anything outside the folder.

After a restart, a tab on it shows an **Open** button, and nothing is built until
you open it. **Remove** in its menu takes it off the list; its folder stays, and
so does what the local node keeps of it.

[`apps/yc`](https://github.com/crabtalk/cydonia/tree/main/apps/yc) in Cydonia's
repository is one to read or load: the Y Combinator directory, kept in tables of
its own. Its pages take `npm install --prefix apps/yc/ui` first.

Agents writing an app read the `apps` resource — see
[What agents are told](../agents/prompts.md).
