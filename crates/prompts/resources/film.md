---
name: film
description: Make, check and revise a film from HTML shots.
---

# Films

A film is a list of shots, played in order. Each shot is an HTML page that
Cydonia draws for a given time, 30 frames a second. Use `film_list` to find
films, `film_read` to read one by its stable reference, such as `#12`, and
`film_add` to make one. Films have no sound.

## Plan it first

Say what the film is for and how long it should run, then list its shots: what
each one shows, and for how many seconds. One idea a shot. Most shots run two to
six seconds, and a viewer needs about a second for every three words on screen.
Give each shot a `line` that says what it is for; the storyboard shows it.

Ask for the size where the user has not said: `widescreen` for a screen, `story`
for a phone, `portrait` or `square` for a feed.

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
once it ends. It plays without its sound. Never call `play()` or set
`currentTime` on one. H.264 in an MP4 or MOV plays on every machine.

Keep fonts, images and data in the shot's directory rather than on the network.

A shot has nothing to click: no buttons, links or players of its own.

## Check it

Call `film_frames` with a `shot` for a sheet of frames from its first to its
last, and look at it: what is on screen at the start, whether anything is cut
off or overlaps, whether the text stays long enough to read, and whether the end
holds. Call it with a `time` for one frame, larger. It answers why a shot did
not draw. Check every shot you wrote or changed before handing the film back.

## Change it

Edit a shot's files at the path from `film_read`, so the shot keeps its id. Use
`film_change_shot` for its title, line or length, `film_move_shot` for its
place, and `film_remove_shot` to take it out with its files. The first and last
frames of neighbouring shots sit beside each other: keep a cut clean by matching
or clearly changing the background.

`film_set_size` changes the whole film. Its shots then stay laid out for the
size they were made at, scaled to cover the new one and cropped, with `fitted`
false. Lay each one out again for the new `width` and `height`, then call
`film_change_shot` with `fitted` set.
