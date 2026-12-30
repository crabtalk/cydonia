---
title: Films
description: Short films an agent makes from HTML shots, played and looked over in a pane.
---

A film is a list of shots, played in order. Each shot is an HTML page an agent
writes, drawn for each moment of the film. **File › New Film** makes one. Films
have a switch in [Features](../general/features.md), and Linux builds have none.

Each shot is a directory in the project,
`.cydonia/films/<film>/<shot>/<take>/`, holding its `index.html` and the CSS,
images, recordings and scripts it loads. Its sound files are in
`.cydonia/films/<film>/sounds/`, and the pictures and recordings you give it in
`.cydonia/films/<film>/media/`.

## Making one

Make a film, then ask an agent for it in a session, naming the film (`#12`):
what it is for, and how long it should run. The agent lists the shots, writes
their pages and checks its own frames. The film plays as it stands at any point,
and a shot is drawn again when its files change.

## Using your own files

Drop pictures, screen recordings or sounds anywhere on the film's pane. They are
copied into the film, so the originals can move or go. The film itself stays as
it is until you ask an agent to use them.

A film takes PNG, JPEG, GIF, WebP and SVG pictures, MP4, MOV and WebM
recordings, and WAV, MP3 and M4A sounds. Files can be dropped on films of
projects on this computer only.

With files in the film, the storyboard has a section each for **Shots**,
**Media** and **Sound**. Under a file is where the film uses it, such as "In
shot 3", or "Not used yet". A shot loads a copy of a picture or a recording, and
the file counts as used while the shot holds one that is unchanged.

Click a file to select it, then say in a session what to do with it: "open with
this". The agent is told which file with your next message.

To delete a file from the film, right-click it and choose **Delete**, or select
it and press Delete. A sound also comes off the tracks wherever it plays; a shot
using a picture or a recording keeps its copy. The original you dropped is not
touched.

## Watching it

| Do | How |
| --- | --- |
| Play and pause | Space, or the play button; a click on the picture pauses it |
| Go to a time | Click or drag on the line |
| Step a frame | ← and → |
| See every shot | The storyboard button, at the top left |
| See the tracks | The arrow at the end of the player |

The storyboard shows a picture of each shot with its name, its length and what
it is for. Click a shot to go to its start; double-click it to see it in the
film.

The tracks show the shots along a ruler, with a line where the film is. Click or
drag on the ruler to go to a time, and click a shot to select it. The line's
colour is **Playhead colour** in **Settings › Appearance**. Under the shots there
is a track for each of the captions, the voice, the music and the sound effects,
while the film has any.

A shot that did not draw says so in its place, with the reason, and is marked
red on the line. The rest of the film still plays.

## Changing it

Say what to change in a session. Select what you mean first: click something in
the paused picture, a shot in the tracks or the storyboard, a file in the
storyboard, or a caption or a sound in the tracks. The agent is told what is
selected with your next message, and where in the film it is. Escape
lets go of it.

An agent changes a shot by making it again. The old one plays until the new one
is ready, marked in the tracks and the storyboard while it is worked on. Then
the two are shown side by side, playing in step. **Keep the new shot** and **Go
back to this** each keep one and delete the other's files. Escape leaves the
choice for later; click the shot in the tracks to come back to it. To stop
waiting for a new one, right-click the shot and choose **Discard New Version**;
its files are deleted.

By hand, in the tracks:

| Do | How |
| --- | --- |
| Make a shot longer or shorter | Select it, then drag its end |
| Move a shot | Drag it along the track |
| Change a caption's words | Double-click it and type; Enter keeps them, Escape does not |
| Make a sound louder or softer | Right-click it, then **Volume** |
| Take out a caption or a sound | Select it, then Delete, or right-click it |

A shot made longer than its page holds its last frame. One made shorter is cut
off, with its captions and its sounds. Those move with their shot; music belongs
to the whole film.

## Sound

You or an agent bring the sound files; Cydonia neither records nor makes any. A film plays
WAV, MP3 and M4A. A sound can be set to go softer while a voice is on. One whose
file is missing or does not play is marked red in the tracks, and the film plays
without it.

## Size

The size button at the top right sets the size of the whole film.

| Size | Pixels |
| --- | --- |
| Widescreen | 1920 × 1080 (16:9) |
| Portrait | 1080 × 1350 (4:5) |
| Square | 1080 × 1080 (1:1) |
| Story | 1080 × 1920 (9:16) |

A shot stays laid out for the size it was made at. In a film of another size it
is scaled to fill the picture and cropped, until an agent lays it out again.

For a phone version of a film you keep, ask an agent for one: "make a phone
version of `#12`". It makes a second film from a copy of the first and lays the
shots out again. The two then change apart, each with its own timing, words and
sounds. Captions sit higher in a Story film, clear of what phone apps lay over
the bottom.

## Exporting

**Export** in the film's menu, while a pane has the film open, writes it to a
file.

| Export | Writes |
| --- | --- |
| MP4 | The whole film at its own size, 30 frames a second, H.264 with AAC sound. macOS and Windows only |
| MP4 without captions | The same, with no captions. There while the film has some |
| This frame as PNG | The frame the film is on, at the film's size |

The player shows how much of an export is written, with a button to cancel it.
It goes on while you work in another tab or space, and after you close the
film's tab: open the film again to see how far it is. A cancelled export leaves
no file, and one that fails names the shot that did not draw or the sound that
does not play.

## Agents

Agents work films with `film_list`, `film_add`, `film_read`, `film_copy`,
`film_set_size`, `film_add_shot`, `film_change_shot`, `film_move_shot` and
`film_remove_shot`, which takes the shot's files with it. `film_remake_shot`
starts a new take of a shot, and `film_offer_take` shows it to you beside the
old one. `film_set_captions` sets a shot's captions, and `film_add_sound`,
`film_change_sound` and `film_remove_sound` its sounds and the film's music.
`film_add_shot` answers the path to write the page at, and `film_frames` shows
the agent a frame, or a sheet of frames across a shot, for which the window must
be open — see [MCP](../agents/mcp.md). The `film` resource agents are given says
how a page follows the film's time.
