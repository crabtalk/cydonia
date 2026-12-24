---
name: apps
description: Build an app for Cydonia — an MCP App, an MCP server whose tools open HTML pages. Use before creating or changing an app.
---

# Apps

An app in Cydonia is an MCP App: an MCP server, and the HTML pages its tools
open. It is built and run outside Cydonia, and belongs to no project: it has no
`#N`.

- If the project already has an MCP server, or the user names a stack, add the
  app there, following the
  [MCP Apps standard](https://modelcontextprotocol.io/extensions/apps/overview).
- Otherwise build it on CrabTalk, starting at <https://crabtalk.ai/llms.txt>.

When it is running, suggest its MCP address with `mcp_add`: the user is asked to
add it. Without that tool, give the user the address to add in
**Settings › MCP**. After you change the server's tools, `mcp_refresh` brings
them to your session with the next message.

## In Cydonia

- A tool's page is drawn under the call that made it, in the session.
- A tool is listed under **Apps**, for the user to open its page in a tab, when
  its `_meta.ui.entrypoints` holds `{ "type": "global" }` and it requires no
  argument. It is then called with none.
- Pages are not shown on Linux.
