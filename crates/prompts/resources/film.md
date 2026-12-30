---
name: film
description: Make, check and revise a film from HTML shots.
---

# Films

A film is a list of shots, played in order. Each shot is an HTML page that
Cydonia draws for a given time, 30 frames a second. Use `film_list` to find
films, `film_read` to read one by its stable reference, such as `#12`, and
`film_add` to make one.

## Plan it first

Say what the film is for and how long it should run, then list its shots: what
each one shows, and for how many seconds. One idea a shot. Most shots run two to
six seconds, and a viewer needs about a second for every three words on screen.
Give each shot a `line` that says what it is for; the storyboard shows it.

Ask for the size where the user has not said: `widescreen` for a screen, `story`
for a phone, `portrait` or `square` for a feed.

## Use the user's files

`files` in `film_read` lists the pictures, recordings and sounds the user
dropped into the film, each with its `path`. Read it before you list the shots,
look at each picture and recording, and plan the film around them. Prefer the
user's own recording or logo to one you would draw.

- For a picture or a recording, copy it from `path` into the shot's directory,
  beside its `index.html`, and load the copy. Leave the file at `path` as it is.
  `shots` lists the shots that hold a copy.
- A sound is in `sounds_path` already: place it with `film_add_sound`, giving
  its name as `file`. `sounds` lists the ids of the sounds that play it.

A file with neither is not used yet. Say so when you hand the film back, where
the user has not told you to leave it out.

## Make a shot

Call `film_add_shot` with a title and its length in seconds. Write the page at
the path it returns, with its CSS, images, fonts and scripts beside it:

```text
.cydonia/films/{film}/{shot}/{take}/index.html
```

Lay the page out for exactly the film's `width` and `height` in CSS pixels. What
is past them is cut off. Use relative paths, inside the shot's own directory.

Cydonia sets the time of the page from outside. Two things follow it:

- **CSS animations and `element.animate()`**, which need nothing else. Every
  animation is paused and set to the shot's time, so put `animation-fill-mode:
  both` on each and place it with `animation-delay`. Animate what moves with
  `@keyframes`, not with transitions.
- **A `seek(t)` function**, where a shot draws with a script: a canvas, WebGL, a
  counter, text being typed. Define it as a global. It is called with the time
  in seconds from the shot's start before each frame, and may return a promise.

```html
<script>
  function seek(t) {
    const k = Math.min(1, t / 1.5);
    document.querySelector("#count").textContent = Math.round(k * 128);
  }
</script>
```

A frame is drawn from its time alone. Frames are drawn in any order, and more
than once, so `seek` works out the whole picture from `t` and keeps nothing from
the call before. These do not follow the film's time and must not drive a shot:
`setTimeout`, `setInterval`, `requestAnimationFrame`, `Date`,
`performance.now()`, `Math.random()` and live data. Use a fixed list of numbers
where a shot needs randomness.

A recording is a `<video src="demo.mp4">` with its file in the shot's directory.
Cydonia sets its time as it does an animation's: it starts with the shot,
`data-from="12.5"` starts it that many seconds in, and it holds its last frame
once it ends. It plays without its own sound. Never call `play()` or set
`currentTime` on one. H.264 in an MP4 or MOV plays on every machine.

Keep fonts, images and data in the shot's directory rather than on the network.

A shot has nothing to click: no buttons, links or players of its own.

## Captions and sound

`film_set_captions` sets every caption of a shot at once, each with its words
and the seconds it is on. The film draws them over the foot of the picture, so
keep the lowest fifth of a shot clear, or the lowest third of a `story`, and
never draw captions in a page. A caption is one line of ten words at most, on
for at least a second for every three words, and says what the voice says while
there is one.

For a sound, put its file in `sounds_path` from `film_read`, then call
`film_add_sound`. Use WAV, MP3 or M4A files the user gave you or that are theirs
to use. You are not given a tool that makes a voice or music: where the film
needs one and there is no file, ask the user for it.

- `voice` and `effect` belong to a `shot` and move with it. `start` is seconds
  into the shot. They are cut off at its end, so make the shot long enough.
- `music` belongs to the film. Give it `under_voice`, about a third of its
  `volume`, so that a voice over it is heard.

`film_frames` shows no sound. Work the times out from the files' lengths and the
shots' `starts`, and tell the user what to listen for.

## Check it

Call `film_frames` with a `shot` for a sheet of frames from its first to its
last, and look at it: what is on screen at the start, whether anything is cut
off or overlaps, whether the text stays long enough to read, and whether the end
holds. Call it with a `time` for one frame, larger. It answers why a shot did
not draw. Check every shot you wrote or changed before handing the film back.

## Change it

While you make the first cut, edit a shot's files in place, at the path from
`film_read`.

Once the user has seen a shot and asks for a change, make it again:

1. `film_remake_shot` starts a new take and answers its path in `new_take`, with
   a copy of the shot's files. The old take goes on playing.
2. Edit the copy, and nothing in the other shots. Where the change needs more or
   less time, call `film_change_shot` with `seconds`: while a new take is being
   made the length is the new take's.
3. Look at it with `film_frames`, the `shot` and `new_take` set.
4. `film_offer_take` with a `note` of a few words on what is different, such as
   `Cards land one at a time`. The user sees both and keeps one. The other's
   files are deleted, so read the film again before the next change.

The context of a message says what the user has selected: a shot, something in
its picture with a selector for it and the time, a caption, a sound with its id
for `film_change_sound`, or one of the film's `files`. "Too fast" is about that
shot alone.

`page_seconds` in `film_read` is there where the user made a shot longer or
shorter by hand: its page was made for that many seconds, and holds its last
frame or is cut off. Time the page for the shot's `seconds` when you next change
it.

Use `film_change_shot` for its title, line or length, `film_move_shot` for its
place, and `film_remove_shot` to take it out with its files. The first and last
frames of neighbouring shots sit beside each other: keep a cut clean by matching
or clearly changing the background.

## Another size

For a version of a film at another size, such as one for phones, make a copy
with `film_copy` and leave the first alone: the two then have their own timing
and words. Use `film_set_size` only where the user wants the film itself
changed.

Either way the shots stay laid out for the size they were made at, scaled to
cover the new one and cropped, with `fitted` false. For each shot:

1. Lay the page out again for the new `width` and `height`. In a copy, edit the
   files in place, at the path from `film_read`; nobody has seen them yet. In a
   film the user has seen, make the shot again as above.
2. Call `film_change_shot` with `fitted` set.
3. Look at it with `film_frames`. Nothing may be cut off, and text must be as
   easy to read as it was: a `story` is watched on a phone, so set type larger
   and stack what stood side by side.

In a `story`, phone apps lay their own buttons over the lowest quarter and the
top tenth. Captions already sit above them; keep what matters out of both. Make
captions shorter where one runs past two lines, and shots shorter where the
first film took its time.
