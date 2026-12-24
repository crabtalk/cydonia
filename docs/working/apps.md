---
title: Apps
description: Programs that run in a view of their own, from your MCP servers, a registry or a folder.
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
turned off. Apps of a server on another machine are not listed, and none are on
Linux.

A page in a tab is held to the same limits as [one in a
session](../agents/mcp.md#pages-in-a-session), and has no session to send
messages to.

## Installing

The other kind of app is a program compiled to WebAssembly.
**File › Install App…** takes one's reference in an OCI registry, such as
`ghcr.io/owner/app:1.0.0`, and installs it. While it starts, an app shows what
it reaches: the tables of its own it keeps, and the hosts it fetches from. Those
hosts are the only ones it can reach.

An app keeps its record and its own tables under
`~/.local/share/cydonia/app/<id>/`.

## Building one from a folder

With **Developer mode** on in **Settings › General**, **File › Load App from
Folder…** takes a Rust crate built against `cydonia-guest`. The app is marked
Local. Opening it builds it with

```sh
cargo build --release --target wasm32-unknown-unknown
```

so the machine needs `rustup target add wasm32-unknown-unknown`. From then on,
saving any file of the crate builds it again and reloads it in its open tabs. A
build error, a trap or a panic shows in the app's tab.

With Developer mode off, loaded apps are neither listed nor built; installed
apps still are.

Agents writing an app read the `apps` resource — see
[What agents are told](../agents/prompts.md).
