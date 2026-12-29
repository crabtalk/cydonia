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

- A tool's page is drawn under the call that made it, in the session. It is 480
  points tall there, whatever `ui/notifications/size-changed` says: fill the
  `height` in `hostContext.containerDimensions`, and scroll what does not fit.
- The server is one app under **Apps**, called by its `serverInfo.title`, with
  each of its pages listed once. A page is called by the title of the first tool
  that opens it.
- The user opens a page in a tab when a tool of it holds
  `{ "type": "global" }` in `_meta.ui.entrypoints` and requires no argument. It
  is then called with none. Any other page is opened by an agent's call: clicking
  it starts a message asking for one.
- `serverInfo.icons` gives the app its icon: a PNG, JPEG or WebP as a `data:`
  URI or at an address on the server's own origin.
- `ui/message` from a page waits for the user to send it: to the session it is in,
  or from a tab, to the agent they pick.
- `ui/update-model-context` tells the agent what the page shows, with each
  message the user sends while it is open. Call it when that changes, with text
  or `structuredContent`, up to 16 KB.
- `ui/set-view-state` keeps what the user would lose when the page reloads, up
  to 64 KB, and `hostContext.viewState` gives it back. It belongs to one tool
  call: a new call starts with `null`. It is not shown to agents.
- `ui/download-file` asks the user where a file goes. Send it from the user's
  click: it is refused while the pointer is not over the page. An `http` or
  `https` link opens in the browser; any other is read from the server.
- The browser tools read, click and screenshot a page that is running:
  `browser_tabs` lists it, and its id goes in `app`. Use them to check what you
  built.
- Pages are not shown on Linux.
