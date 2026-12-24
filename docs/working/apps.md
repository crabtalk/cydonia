---
title: Apps
description: MCP Apps from your servers, each in a view of its own.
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

When a server says its tools or pages changed, a tab with its app open calls the
tool again and shows the new page. For a server that does not say, **Open
again** does.

After a restart, a tab shows its app with what the tool answered last, without
calling it again; the page itself is fetched, and can call its server's tools as
it did. Signing out of the server, changing it or removing it forgets that
answer. An app with none kept shows an **Open** button.

An app that does not open says why in its tab: its server is not connected, the
app's tool failed, or the server needs you to sign in, with a **Sign In** button.

The list is what each server offered when Cydonia last asked it for its tools:
in **Settings › MCP**, when a session starts and when an app opens. An app is
gone from the list, and its tabs close, once its server stops offering it or is
turned off. Apps of a server on another machine are not listed, and none are on
Linux.

A page in a tab is held to the same limits as [one in a
session](../agents/mcp.md#pages-in-a-session), and has no session to send
messages to.

## Building one

An app is an MCP server with pages, built and run outside Cydonia with any
stack. Once it is running, add its address with the **+** on **Apps**, or in
**Settings › MCP › Add Server**. An agent that built it can suggest it, which
opens the same dialog filled in for you to press **Add**.
An address on your computer, such as `http://127.0.0.1:3000/mcp`, can be plain
`http://`.

[CrabTalk](https://crabtalk.ai) hosts MCP Apps, and
[`apps/yc`](https://github.com/crabtalk/cydonia/tree/main/apps/yc) in Cydonia's
repository is one made for it: the Y Combinator directory, kept in tables of its
own.

Agents building an app read the `apps` resource — see
[What agents are told](../agents/prompts.md).
