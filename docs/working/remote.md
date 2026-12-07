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
