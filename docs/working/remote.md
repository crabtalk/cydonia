---
title: Machines
description: Connecting the window to cydonia-server on another machine, or on this one as a process of its own.
---

A machine is somewhere `cydonia-server` runs: another computer reached over
ssh, or this one, with the server as a process of its own. Connecting attaches
the window to that machine's runtime. Machines are on macOS and Linux.

## Adding a machine

The **+** on the sidebar's **Machines** heading adds one:

- **Over ssh** takes a **Host**: `user@host`, or a `Host` from
  `~/.ssh/config`. A blank name takes the host's.
- **This machine** needs no host.

**Connect** saves the machine and connects to it. Saved machines are kept in
`~/.config/cydonia/machines.toml`.

## Connecting

ssh is the system's own `ssh`, so `~/.ssh/config`, the ssh agent and the known
hosts apply. When ssh asks for a password or a two-factor code, a dialog asks
for it; cancelling it cancels the connection.

The first connection to a host installs the `cydonia-server` of this version of
Cydonia in `~/.cupola/` there. This machine runs the `cydonia-server` beside the
app, where there is one. Otherwise, the server comes from the release of this
version.

The server keeps running on its machine after the window disconnects, with its
state in `~/.cupola/cydonia-server`.

## Status

The mark before a machine's name shows where its connection stands, and its
tooltip names it: an orb while connecting or reconnecting, a check once
attached, a struck-through circle once gone.

| Status       | Meaning                                            |
| ------------ | -------------------------------------------------- |
| Connecting   | Opening the first connection.                      |
| Attached     | Connected, the window attached to its runtime.     |
| Reconnecting | The connection was lost and is being opened again. |
| Gone         | Not connected.                                     |

A Gone machine's tooltip also says why its connection ended, where it ended
on its own.

A lost connection is opened again without losing what was on its way. After
three failed attempts in a row, the machine is Gone.

A press on a machine's row, or its `···`, opens its menu: **Connect** or
**Disconnect**, and **Remove**, which disconnects and forgets the machine.

## Projects on a machine

While a machine is connected, the **+** on the sidebar's **Projects** heading
offers **Folder on this machine…** and a **Folder on** each connected machine.
A machine's folder picker starts in its home directory: a press on a directory
lists it, **..** goes up, and **Open** opens the folder named in the field.

A machine's projects are listed under its row in the **Machines** section,
with its agents after them. Its projects hold its sessions, articles, boards,
tables, canvases and designs, as a project on this machine does. Its agents are
the ones kept on that machine, and a session started as one runs there.

## Pictures and designs on a machine

The pictures in a machine's articles, cards and canvases, and its designs'
artboards, are copied to this computer as they are shown, each file once for
its content, and shown from the copy. A file changed on the machine is copied
again. The copies are kept in `~/.local/share/cydonia/remote/`, at most 2 GiB
of them: past that, the ones shown longest ago are removed first. Removing a
machine removes its copies.

A machine's files are not offered to this computer's apps: there is no
**Reveal in Finder** or open-with button for them.

## Terminals and the right panel on a machine

A terminal on a machine's project runs on that machine. Over ssh, it goes
through the connection already open, with no second login, and starts in the
remote login shell at the project's directory. On a machine that is this
computer, it is this computer's shell at the same path. A session started as an
agent that runs in a terminal runs there the same way.

An ssh terminal ends when its connection does, and says so: its tab stays open
with **Connection to** the machine **closed**. A terminal on a machine that is
not connected says that it is not connected. Terminals over ssh are not
reopened with the window. A terminal on this computer keeps running when its
machine disconnects.

The right panel's file tree and review of a machine's project are read on that
machine. While it is not connected they wait, and they are read once it is
connected again.

## While a machine is not connected

A machine that is not connected keeps its projects listed, and each of its
entries says **Not connected** in its title row. Articles, boards, tables,
canvases and designs on it can still be edited: the changes are sent once the
machine is connected again, and a change made over one another writer saved in
the meantime is handled as it is on this machine. Its sessions take no prompt
and no permission answer, and the composer names the machine that is not
connected. Pictures and artboards already copied still show.

Connecting again reads the machine afresh, then sends what is waiting.

Removing a machine closes its projects in the window.
