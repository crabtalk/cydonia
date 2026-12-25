---
title: Installing agents
description: Adding an ACP agent from the registry, or pointing Cydonia at a command you already have.
---

Cydonia runs any agent that speaks [ACP](https://agentclientprotocol.com). An
agent is a program Cydonia launches and talks to over stdio.

## Supported agents

Cydonia supports Claude Code, Codex, Antigravity, Grok Build, Pi and OpenCode:
each installs from **Settings › Agents**, runs in a session or a
[terminal](./sessions.md#agents), goes on with a terminal session it began, and
has its [skills](./skills.md) in the library.

Every other agent in the ACP registry installs from the same place, under
**More ACP agents**, and runs in a session. Any other ACP agent runs from an
entry [written by hand](#by-hand).

## How agents run

Cydonia starts an agent when you open a session on it, and talks to it over
ACP: it hands the agent your messages and the project's tools, and shows what
the agent does. The agent does the work, with its own model and its own
sign-in; Cydonia calls no model itself.

Some agents speak ACP themselves: OpenCode, Cursor, Gemini, Antigravity (`agy
acp`) and Grok Build (`grok agent stdio`). Cydonia runs the copy already on your
`PATH` when there is one, and installs its own otherwise.

Others speak only their own protocol, so the registry pairs them with an
adapter that speaks ACP on their behalf, and the adapter is what Cydonia
installs:

| Agent | Adapter |
| --- | --- |
| Claude Code | `@agentclientprotocol/claude-agent-acp` |
| Codex | `@agentclientprotocol/codex-acp` |
| Pi | `pi-acp` |

The Claude Code adapter is built on the Claude Agent SDK and runs a Claude CLI
it carries with it. To have it run the `claude` you already have, set
`CLAUDE_CODE_EXECUTABLE` in the agent's `env` in `settings.toml`.

An install lands in `~/.local/share/cydonia/agents/<id>/` and adds one entry to
`settings.toml`; removing the agent deletes that directory and that entry. A
program on your `PATH` is never installed over, updated or removed. Installing
writes nothing of an agent's own configuration; Cydonia writes to it only when
you switch one of the agent's skills on or off.

## From the registry

**Settings › Agents** lists what is on this machine, then the supported agents
that are not, then **More ACP agents**, which unfolds the rest of the ACP
registry. The search covers all of them. Installing one downloads and unpacks it
under `~/.local/share/`, and writes an entry into `settings.toml` pointing at
the unpacked executable.

## Already installed

When OpenCode (`opencode acp`), Cursor (`cursor-agent acp`), Gemini
(`gemini --acp`), Antigravity (`agy acp`) or Grok Build (`grok agent stdio`) is
on your `PATH` and `settings.toml` names no entry for it,
Cydonia runs that one. **Settings › Agents** shows the path it runs from, and
nothing to install or update: the program is yours to update.

## Signing in to Grok Build

Run `grok login` in a terminal; Cydonia's sessions use the same sign-in. To use
an API key instead, set `XAI_API_KEY` in the environment, or in the `env` of the
agent's entry in `settings.toml`:

```toml
[[agents]]
name = "Grok Build"
id = "grok-build"
command = "grok"
args = ["agent", "stdio"]
env = { XAI_API_KEY = "xai-…" }
```

## By hand

Write the entry yourself in `~/.config/cydonia/settings.toml`:

```toml
[[agents]]
name = "my-agent"
command = "path/to/agent"
args = ["--acp"]
# env = { KEY = "VALUE" }
```

A hand-written entry has no registry id and is never touched by the installer.

## Pinning

`npx`, `bunx` and `pnpx` resolve a package name against the registry on every
launch, so `npx pkg@latest` is a different program each time. Cydonia checks
whether every package an entry names carries an exact version, and says so where
one does not. Pin the version:

```toml
[[agents]]
name = "pinned-agent"
command = "npx"
args = ["some-acp-agent@1.4.2"]
```

## Running one

An installed agent is reachable from a session. ⌘N talks to whichever agent the
project last used; ⌥⌘N starts a session on the next one. See
[Sessions](./sessions.md).
