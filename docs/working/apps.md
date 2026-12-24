---
title: Apps
description: MCP Apps from your servers, each in a view of its own.
---

An app draws a view of its own in Cydonia. It belongs to no project: it has no
`#N`, and is listed under **Apps** in the sidebar and in the library's Apps tab.

## From your MCP servers

Every [MCP server you add](../agents/mcp.md#servers-you-add) that has
[MCP Apps](https://modelcontextprotocol.io/extensions/apps/overview) pages is an
app. One with several pages folds like a project, with its pages under it. One
with a single page is one row, with its server's name beside it. A page is named
after the tool that opens it.

An app wears its server's own icon, where that is a PNG, JPEG or WebP the server
sends in place or keeps at its own address.

A page opens in one of two ways, as its server says:

- In a tab, with no agent, where the server marks its tool with the `global`
  entrypoint and the tool needs no argument. Opening it calls the tool with
  none. **Open again** in its menu calls the tool once more. Only you open a
  page this way: a page, a server or an agent cannot.
- By an agent, for every other page. Clicking it starts a message in the session
  in front, or in your agent's latest one, asking to open the page. You finish
  the message and send it, and the page is drawn in the session.

When a server says its tools or pages changed, a tab with its page open calls the
tool again and shows the new page. For a server that does not say, **Open
again** does.

After a restart, a tab shows its page with what the tool answered last, without
calling it again; the page itself is fetched, and can call its server's tools as
it did. Signing out of the server, changing it or removing it forgets that
answer. A page with none kept shows an **Open** button.

A page that does not open says why in its tab: its server is not connected, the
app's tool failed, or the server needs you to sign in, with a **Sign In** button.

The list is what each server had when Cydonia last asked it for its tools: in
**Settings › MCP**, when a session starts and when a page opens. A page is gone
from the list, and its tabs close, once its server stops offering it or is
turned off. Apps of a server on another machine are not listed, and none are on
Linux.

A page in a tab is held to the same limits as [one in a
session](../agents/mcp.md#pages-in-a-session).

### Its place and its files

A page can save its place, such as a filter or the open item, and has it back
after a restart. The place belongs to that opening of the page: **Open again**,
or a change of its server's tools, starts over. In a session, each page keeps
its own until you delete the session. It stays on the computer the server is
connected from, is not shown to agents, and is deleted with the server or, for
a page in a tab, when you sign out.

Clicking a page that saved its place returns to it without calling the server's
tool. **Open again** calls it.

A page can save a file, such as an export, when you ask for one in it. Cydonia
asks where it goes, and nothing is written until you pick a place. A file the
page links to on the web opens in your browser.

## An app and your agents

A page in a tab can write a message for an agent, such as "take this issue". It
waits at the foot of the tab. Pick the agent it goes to and press **Send**, or
**Dismiss** it: nothing is sent until you do. It lands in that agent's current
session, and starts a new one only where the agent has none. The tab stays in
front.

A page can also say what it shows: the issue open in it, a filter, a selection.
An agent is told with each message you send it, so "fix this one" says enough.
It is told of the app pages on screen in tabs, whichever session you write in,
and of the latest pages in the session itself. They are given to it as the
page's words, not yours.

An agent can also see and use a page with the
[browser tools](../agents/mcp.md): read it, click, type and take a screenshot of
it. It reaches the pages running in tabs and in its own project's sessions. A
message the page writes still waits for you.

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
