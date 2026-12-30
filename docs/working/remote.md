---
title: Remote projects
description: Opening a folder on another computer as a project, through cydonia-server over ssh.
---

A remote project is a folder on another computer, where `cydonia-server` runs,
opened in the window over ssh. Connecting attaches the window to that server's
runtime. Remote projects are on macOS and Linux.

## Connecting

The **+** on the sidebar's **Projects** heading offers **Open**, a folder on
this computer, and **Connect**, which asks for the server:

1. Type the ssh target, `user@host` or a `Host` from `~/.ssh/config`, or pick a
   saved server, and press Enter. Saved servers are kept in
   `~/.config/cydonia/machines.toml`.
2. When ssh asks for a password or a two-factor code, the same dialog asks for
   it. Cancelling it cancels the connection.
3. Once connected, the dialog lists the folders in your home directory there.
   A press on a folder, or Enter on a path typed in the field, goes into it;
   **..** goes up. **Open** opens the folder shown as a project.

Cancelling before **Open** disconnects from the server.

ssh is the system's own `ssh`, so `~/.ssh/config`, the ssh agent and the known
hosts apply.

The first connection to a host installs the `cydonia-server` of this version of
Cydonia in `~/.cupola/` there. This computer runs the `cydonia-server` beside
the app, where there is one. Otherwise, the server comes from the release of
this version.

The server keeps running after the window disconnects, with its state in
`~/.cupola/cydonia-server`.

To try it on one Mac, turn on **Remote Login** (System Settings › General ›
Sharing) and connect to `localhost`.

## Status

A remote project's row in the sidebar carries its server's mark where a
project's folder icon goes, and its tooltip names the status: an orb while
connecting or reconnecting, a check once attached, a struck-through circle once
gone.

| Status       | Meaning                                            |
| ------------ | -------------------------------------------------- |
| Connecting   | Opening the first connection.                      |
| Attached     | Connected, the window attached to its runtime.     |
| Reconnecting | The connection was lost and is being opened again. |
| Gone         | Not connected.                                     |

A Gone server's tooltip also says why its connection ended, where it ended on
its own.

A lost connection is opened again without losing what was on its way. After
three failed attempts in a row, the server is Gone.

A remote project's menu holds **Disconnect**, or **Reconnect** once its server
is Gone, beside **Remove project**.

## Managing servers

The server button at the foot of the sidebar, left of Settings, lists every
saved server: its mark, its ssh target and how many of its projects are open.
Each one has **Connect** or **Disconnect**, and **Remove**, which asks first,
then closes the server's projects in the window, removes the pictures copied
from it and forgets it.

Removing a server's last project leaves the server connected; disconnect it
here.

## What a remote project holds

A remote project holds its sessions, articles, boards, tables, canvases, designs
and films, as a project on this computer does. Its **+** offers the agents kept
on its server, each with its program's mark where the agent registry lists the
program, and a session started as one runs there. Where no agent works in the
project yet, the **+** makes one.

**Agents**, in the project's `···`, edits the agents working in it, or makes a
new one. They are kept on the server, and the editor offers the projects open
there and the programs installed there. Changing one's handle, mode or model
does on the server what it does on [this computer](../agents/sessions.md). The
sidebar's Agents section lists this computer's agents alone.

## Pictures and designs on a machine

The pictures in a machine's articles, cards and canvases, and its designs'
artboards, are copied to this computer as they are shown, each file once for
its content, and shown from the copy. A file changed on the machine is copied
again. The copies are kept in `~/.local/share/cydonia/remote/`, at most 2 GiB
of them: past that, the ones shown longest ago are removed first.
A film's shots are read from the machine as they play, and not copied. An agent
on a machine is given the film tools where `films` is on in that machine's
`settings.toml`.

A picture pasted or dropped into an article or card of a machine's project,
or attached to a message in one of its sessions, is written to the machine,
in the assets folder it would be in on this computer. It shows once the
machine has it.

A machine's files are not offered to this computer's apps: there is no
**Reveal in Finder** or open-with button for them.

A canvas web frame showing an HTML file of a machine's project loads it, and
every file it asks for under the project, from the machine as the page asks.
The frame loads again when a file in the page's folder changes there. While
the machine is not connected the page does not load.

## Terminals and the right panel on a machine

A terminal on a machine's project runs on that machine. Over ssh, it goes
through the connection already open, with no second login, and starts in the
remote login shell at the project's directory. A session started as an agent
that runs in a terminal runs there the same way.

An ssh terminal ends when its connection does, and says so: its tab stays open
with **Connection to** the machine **closed**. A terminal on a machine that is
not connected says that it is not connected. Terminals over ssh are not
reopened with the window.

The right panel's file tree and review of a machine's project are read on that
machine. While it is not connected they wait, and they are read once it is
connected again.

A file opened from the tree is read and saved on the machine, and read again
when it changes there. A save made while the machine is not connected is sent
once it is connected again; the text stays as typed until it is saved. A save
over a file that changed on the machine since it was read is refused, as on
this computer. A machine's file has no open-with button.

## While a machine is not connected

A machine that is not connected keeps its projects listed, and each of its
entries says **Not connected** in its title row. Articles, boards, tables,
canvases, designs and films on it can still be edited: the changes are sent once
the machine is connected again, and a change made over one another writer saved
in the meantime is handled as it is on this machine. Its sessions take no prompt
and no permission answer, and the composer names the machine that is not
connected. Pictures and artboards already copied still show.

Connecting again reads the machine afresh, then sends what is waiting. Each
change is made on the machine once, even when the connection ended while it
was being sent. A change the machine had not answered when its server was
started afresh is lost.
