---
title: Films
description: Short films an agent makes from HTML shots, played and looked over in a pane.
---

A film is a list of shots, played in order. Each shot is an HTML page an agent
writes, drawn for each moment of the film. **File › New Film** makes one. Films
have a switch in [Features](../general/features.md), and Linux builds have none.

A film has no sound.

Each shot is a directory in the project,
`.cydonia/films/<film>/<shot>/<take>/`, holding its `index.html` and the CSS,
images, recordings and scripts it loads.

## Making one

Make a film, then ask an agent for it in a session, naming the film (`#12`):
what it is for, and how long it should run. The agent lists the shots, writes
their pages and checks its own frames. The film plays as it stands at any point,
and a shot is drawn again when its files change.

## Watching it

| Do | How |
| --- | --- |
| Play and pause | Space, or the play button; a click on the picture pauses it |
| Go to a time | Click or drag on the line |
| Step a frame | ← and → |
| See every shot | The storyboard button |
| See the tracks | The arrow at the end of the bar |

The storyboard shows a picture of each shot with its name, its length and what
it is for. Click a shot to go to its start; double-click it to see it in the
film.

The tracks show the shots along a ruler, with a line where the film is. Click or
drag on the ruler to go to a time, and click a shot to select it. The line's
colour is **Playhead colour** in **Settings › Appearance**.

A shot that did not draw says so in its place, with the reason, and is marked
red on the line. The rest of the film still plays.

## Changing it

Say what to change in a session. Select what you mean first: click something in
the paused picture, or a shot in the tracks or the storyboard. The agent is told
what is selected with your next message, and where in the film it is. Escape
lets go of it.

An agent changes a shot by making it again. The old one plays until the new one
is ready, marked in the tracks and the storyboard while it is worked on. Then
the two are shown side by side, playing in step. **Keep the new shot** and **Go
back to this** each keep one and delete the other's files. Escape leaves the
choice for later; click the shot in the tracks to come back to it.

By hand, in the tracks:

| Do | How |
| --- | --- |
| Make a shot longer or shorter | Select it, then drag its end |
| Move a shot | Drag it along the track |

A shot made longer than its page holds its last frame. One made shorter is cut
off.

## Size

The size button at the end of the bar sets the size of the whole film.

| Size | Pixels |
| --- | --- |
| Widescreen | 1920 × 1080 (16:9) |
| Portrait | 1080 × 1350 (4:5) |
| Square | 1080 × 1080 (1:1) |
| Story | 1080 × 1920 (9:16) |

A shot stays laid out for the size it was made at. In a film of another size it
is scaled to fill the picture and cropped, until an agent lays it out again.

## Exporting

**Export** in the film's menu, while a pane has the film open, writes it to a
file.

| Export | Writes |
| --- | --- |
| MP4 | The whole film at its own size, 30 frames a second, H.264. macOS only |
| This frame as PNG | The frame the film is on, at the film's size |

The bar shows how much of an export is written, with a button to cancel it.
Closing the film's tab cancels it too. A cancelled export leaves no file, and
one that fails names the shot that did not draw.

## Agents

Agents work films with `film_list`, `film_add`, `film_read`, `film_set_size`,
`film_add_shot`, `film_change_shot`, `film_move_shot` and `film_remove_shot`,
which takes the shot's files with it. `film_remake_shot` starts a new take of a
shot, and `film_offer_take` shows it to you beside the old one. `film_add_shot` answers the path to write
the page at, and `film_frames` shows the agent a frame, or a sheet of frames
across a shot, for which the window must be open — see
[MCP](../agents/mcp.md). The `film` resource agents are given says how a page
follows the film's time.
