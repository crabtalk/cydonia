---
title: Sessions
description: One agent working in one project — starting it, watching it, and what it leaves behind.
---

A session is one agent working in one project. It is the only thing that starts
an agent; turning `sessions` off in [Features](./../general/features.md) stops
them all.

## Agents

Sessions are listed under their agent, in the sidebar's **Agents** section, not
under a project. Projects hold the artifacts: articles, boards, canvases,
designs and tables.

An agent is a name, a program from **Settings › Agents**, and a **Workspace**:
the open project its sessions run in. **+** on the Agents heading makes one;
**Edit agent…** in an agent's menu changes it. A session's transcript is kept
in its project's `.cydonia/`.

To work in a particular project, start the session from an agent whose
workspace is that project. Several agents can run the same program, one per
project.

| Start | Where |
| --- | --- |
| **+** on an agent's row | A session as that agent, in its workspace |
| **+** on a project's heading | A session as an agent working in that project; with none, **New agent…** in it |
| ⌘N | A session as the agent of the session in front; with none, as the first agent working in the project in front, else the agent used last, else the first agent listed |
| ⌥⌘N | The palette's page of agents, the one ⌘N would start as selected |

With no agent yet, ⌘N opens **New agent** on the focused project and an
installed program.

For more than one at a time, see [Running several agents](./orchestration.md).

## Working

- A turn is split into runs of work in the transcript rather than one unbroken
  stream, so a long turn can be read as it goes.
- Quote what an agent said to answer a particular line of it.
- Attach an image to a message, or drop pictures anywhere on the session pane.
- Type `@` in the message field to link a session, article or board of the project, as in an article — see [Articles](../working/articles.md#links-to-sessions-articles-and-boards).
- Type `/` for the agent's commands, its skills among them — see
  [Skills](./skills.md).
- Fork a session to take a conversation in a second direction without losing
  the first.
- A session can work in any project Cydonia has open, not only the one it
  started in.

## Terminal runs

An agent can also run in a terminal of its own, its own interface rather than
Cydonia's transcript. **Session** in the agent's editor is **GUI**, **Terminal**
or **Choose on creation**, where the agent's `+` offers both; dragging an agent
onto a pane always starts a GUI session.

Cydonia knows the command for the agents it recognizes, and starts them with
the first prompt. For any other, give the command under **Terminal**;
**Advanced terminal settings** override the command, its arguments and its
environment. Claude Code and Codex started in a terminal are given Cydonia's
MCP server.

A terminal run is filed in the project like any session, with a number such as
`@claude#7`, but keeps no transcript: its conversation is the agent's own. It is
called by the title the agent sets on its terminal, unless you rename it. Claude
Code, Pi, OpenCode and Grok Build start it under a session ID Cydonia gives
them, kept with the run; a Codex run's is read from Codex's `sessions` folder once Codex has
written it there, and an Antigravity run's is reported by the hook Cydonia adds
to Antigravity's `~/.gemini/config/hooks.json`, under `cydonia`, when it starts
one. Where Codex began several conversations in the directory during the run,
Cydonia does not choose between them, and `codex resume` opens on its list.

A terminal run whose process is gone, such as one running when Cydonia last
quit, starts again on that session when you bring it forward, by the agent's own
command: `claude --resume`, `codex resume`, `pi --session-id`, `opencode
--session`, `grok --resume` or `agy --conversation`. One without a session ID starts a new
conversation. One that ended with an error, or whose connection was lost, keeps
its terminal on screen with **Start again** under it.

**Terminate** in its menu stops the process and archives the session, and so
does the process exiting by itself without an error. **Resume** in an archived
one starts it again; **Delete** removes it from Cydonia. `session_wait` refuses
one.

## The rail

A session pane wide enough to leave a gutter beside the text carries a column
of marks down its left edge, one per turn. It answers two things at once: how
much of the session is on screen, and which turn of it you are on.

- The brightest mark is the turn you are reading — the first one on screen,
  counting from the top of the pane. Scrolling to the end does not move it to
  the last turn; it stays on whichever turn heads the screen.
- The marks under it are the other turns on screen. Any part of a turn counts,
  so a prompt half cut off by the top edge is still lit.
- Every other turn in the session is dim.
- Hover a mark for the prompt that opened its turn. Press it to jump there;
  pressing the last one also puts the pane back to following the agent as it
  writes.

A turn behind the composer is not on screen, and its mark stays dim.

The last few turns of a long session cannot be brought to the top of the pane
by scrolling. Press their marks to read them.

## Linking turns

Each of these copies a link to turns of the session, such as `cydonia://cydonia@claude#3:5-7`, to paste into an article — see [References](../working/references.md#as-a-link). A session that has not been saved yet is saved first, so the link has a number to name.

- Hover one of your messages and press its link button for the turn it opens.
- Shift-press a mark on the rail to select from the turn you are reading to that one; the menu over it copies the range.
- Select text in a message and choose **Link** for the turn it is in.

## Notifications

When a turn finishes while Cydonia is in the background, the system is told,
and so it is when an agent stops to ask for permission, since the turn waits on
your answer. A turn you watched finish is one you already know about, so
nothing is posted while the app is in front. Turn it off with `notify_turns` in
[Settings](./../reference/settings.md).

## Agents

An agent is a name for an agent program working in one project, with that
program's mode and model settings. Make one with **File › New Session As › New
Agent…**, the `+` on the sidebar's Agents heading, or **New agent** in Settings
› Agents, where every agent is listed with **Edit**. **Make agent from this…**
on a session's `···` makes one from that session's project, program and
settings, and the session becomes the agent's.

The sidebar lists each agent under Agents with its sessions under it, most
recently used first. The `+` on an agent starts a session as it, and its `···`
edits, renames or removes it. Drag an agent onto a pane to start a session as it
there: an edge of the pane opens it beside, the middle stacks it in front.
**File › New Session As** lists every agent, then **New Agent in ‹project›…**
for each open project no agent works in, with **New Agent…** last; picking an
agent starts a session as it in the focused pane. In the palette it is a page
of its own: ⌥⌘N opens it, typing narrows it by name or project, and Esc, or ⌫
in an empty search, goes back. A session started before agents stays under its
project.

- An agent's handle, such as `@neon`, names it in links to its sessions. Set it
  in **Handle**; left empty, it is made from the name. No two agents share one.
- Changing an agent's handle renames its sessions with it: `@neon#3` becomes
  `@argon#3`, or the next free number where `@argon` had a third session there
  already. Links written with the old handle still open them.
- Each agent wears a pixel blob drawn from its id. Click the blob in the editor
  to draw another; **Save** keeps the one shown.
- The modes and models on offer are the ones the program reported the last time
  a session ran on it in that project. Before then there are none to pick.
- A mode or model picked in the message field of a session started as an agent
  is saved to that agent.
- Changing an agent's program leaves its sessions on the program they started
  on, with their own mode and model. A pick in one of them is that program's
  default in the project, not the agent's.
- **Remove** deletes the agent. Its sessions leave the sidebar; the library
  still lists them.

Agents are kept in `~/.config/cydonia/agents/`, one folder per agent.

## What it leaves behind

An agent's edits land in the window you were writing in. Each agent numbers
its own saved sessions in the project, `@claude#3` — see
[References](./../working/references.md#agents-and-sessions). Sessions saved
before agents numbered their own keep their entry number, such as `#43`.

Through [MCP](./mcp.md), an agent in a session reads and writes the project's
articles and boards directly. That is how a turn ends as an artifact on disk
rather than as scrollback.
