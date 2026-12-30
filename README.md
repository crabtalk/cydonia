# Cydonia

[![Crates.io](https://img.shields.io/crates/v/cydonia?logo=rust&logoColor=white)](https://crates.io/crates/cydonia) [![Docs](https://img.shields.io/badge/docs-cydonia.sh-blue)](https://cydonia.sh/docs) [![License](https://img.shields.io/crates/l/cydonia)](LICENSE) [![Discord](https://img.shields.io/discord/1481168707391852659?logo=discord&logoColor=white&label=discord&color=5865F2)](https://discord.gg/yGZDYnwbx6)

![A pixel knight gallops across Cydonia, on Mars, at a blue sunset](https://github.com/user-attachments/assets/fa9793f7-3953-4cec-97bb-6076e8876ce9)

An open-source, native knowledge base for coding agents, written in Rust on
[GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) and
[Bezel](https://github.com/crabtalk/bezel). Its articles, boards, tables,
canvases, designs and films live in your project directory, where Claude Code,
Codex and any [ACP](https://agentclientprotocol.com) agent read and write them
over MCP.

```sh
curl -fsSL https://cydonia.sh/install.sh | sh
```

On Windows, `irm https://cydonia.sh/install.ps1 | iex`. To build from source,
`cargo install cydonia`.

## Entries

Everything in a project is an entry, numbered so you and your agents can cite
it (`#12`, or `#12:5-7` for lines 5 to 7).

| Entry | What it is | On disk, under `.cydonia/` |
| --- | --- | --- |
| Articles | Block-editor documents with embeds and `/` commands | `articles/<id>/content.md` |
| Boards | Cards in columns, handed to agents a card or a column at a time | `boards/<id>/board.toml` |
| Tables | Rows edited like a spreadsheet | `data.db` |
| Canvases | Text, images and other entries laid out freely | `canvases/<id>/content.canvas` |
| Sessions | Any ACP agent, in a pane or a terminal | `sessions/<id>.json`, `<id>.jsonl` |
| Designs | Live HTML artboards, reviewed at each device's size | `designs/<id>/<page>/index.html` |
| Films | Shots written as HTML pages, played in order | `films/<id>/<shot>/<take>/index.html` |

## Where things live

```
~/.config/cydonia/   settings.toml, mcp.toml, the agent catalogue cache
~/.local/share/      installed agents
<project>/.cydonia/  that project's entries and store
```

A project's own store carries a `.gitignore` — none of what cydonia writes
there is the project's source. More in
[Where things live](https://cydonia.sh/docs/general/files).

## Documentation

- [Getting started](https://cydonia.sh/docs/general/getting-started)
- [Features](https://cydonia.sh/docs/general/features): what to switch on and
  off
- [Installing agents](https://cydonia.sh/docs/agents/install): from the ACP
  registry, or your own
- [References](https://cydonia.sh/docs/working/references): the numbers
  entries go by, and how agents use them

## Development

To send a change, read [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
