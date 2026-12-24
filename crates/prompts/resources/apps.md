---
name: apps
description: Write an app for Cydonia — an MCP App, a CrabTalk service in Rust whose tools open HTML pages, built with the crab CLI and loaded from its folder. Use before creating or changing an app.
---

# Apps

An app is an MCP App: an MCP server's tool and the HTML page that shows what it
answered. The kind you write here is a CrabTalk service, a Rust crate with a
`crab.toml`, its pages a web project in `ui/`. It can be anywhere on disk, and
belongs to no project: it has no `#N`.

The user loads it with **File › Load App from Folder…**. You cannot load it.
Cydonia then lists it under Apps, marked Local; opening it builds it, has the
local `crab node` serve it, and shows its page in a tab. From then on, saving a
file of it builds it again and reloads its open tabs. A build error shows in the
tab, as `crab` wrote it.

`crab` has its own skills for the details, which its MCP server and plugin
carry: `crab-build` for the service, `crab-ui` for its pages and `crab-ship` for
deploying to CrabTalk Cloud. Read those where you have them.

## Start one

It takes `crab` 0.2.4 or newer and `npm`. `crab --version` says which is
installed, `crab update` updates it, and where there is none the user installs
it from <https://crabtalk.ai>.

```sh
crab new tally --ui vanilla    # or svelte, react
npm install --prefix tally/ui
crab --context node deploy tally
```

The last command is what Cydonia runs on each build. Run it yourself to see that
the app builds. `--context node` is the local node; without it, a deploy may go
to the user's CrabTalk account.

## The tool that opens it

```rust
/// Show the tally
#[tool(access = "public", query, ui = "tally", prompt = "show my tally")]
pub fn show() -> Result<Tally> {
    Ok(Tally { count: berm_lang::get(COUNT)? })
}

/// What `show` answers.
#[derive(Schema)]
pub struct Tally {
    pub count: Option<String>,
}
```

- `ui` names the page, `ui/dist/tally.html` once built.
- Cydonia opens a loaded app at its first tool with `query`, `ui` and no required
  argument, and calls it with none. An app without one does not open.
- That tool is called again on each reload. `query` tools read and never write.
- Return a `#[derive(Schema)]` struct from every tool a page reads: the page gets
  a JSON object.
- What the page saves goes through a tool of its own without `ui`, into the
  service's storage.
- Every page in `ui/dist` is named by some tool's `ui`, and every `ui` names a
  page there; `crab` refuses the build otherwise.

## The page

One HTML file with its scripts and styles inlined, which the project `crab new`
writes does already. It speaks to Cydonia with `App` from
`@modelcontextprotocol/ext-apps`:

```ts
const app = new App({ name: "tally", version: "1.0.0" });
app.ontoolresult = (result) => draw(result.structuredContent);
await app.connect();

const saved = await app.callServerTool({ name: "add", arguments: { by: 1 } });
if (saved.isError) { /* its text content says why */ }
```

- Set the handlers before `connect`.
- Keep nothing in `localStorage`, cookies or IndexedDB: state goes through tools.
- `ui/crab.d.ts` types every public tool. Each build writes it; never edit it.
- Follow the theme with `applyDocumentTheme` and `applyHostStyleVariables`, from
  `app.getHostContext()` and `app.onhostcontextchanged`.
- The page is framed at the tab's size, and at the height it asks for in a
  session.
- It reaches no origin it does not declare. In `crab.toml`:

  ```toml
  [ui.pages.tally]
  title = "Tally"
  csp = { connect_domains = ["https://api.example.com"] }
  ```

  `resource_domains` is for scripts, styles, pictures and fonts, `frame_domains`
  for frames. Prefer a tool that fetches, its hosts under `[http] fetch`.

## What to know

- A tab restored after a restart shows an Open button until the user opens the
  app again.
- What the app stores is kept by the local node, across builds.
- Files under `target/`, `node_modules/`, hidden directories and the built pages
  are not watched, nor is anything outside the app's folder. After an
  `npm install`, the user presses **Build again** or saves a file.
- Apps are not shown on Linux.
