---
name: design
description: Create, verify and revise Design artboards.
---

# Design entries

Use `design_list` to find existing designs and `design_read` to read one by
its stable reference, such as `#12`. Use `design_add` to create a new design.
The Design canvas lays out its artboards in rows and columns at a shared
viewport width. A row is as tall as its tallest artboard. A reviewer can pan,
zoom, drag an artboard to another cell, or expand an artboard to interact with
it.

A design at a slide size (1920 × 1080, 1440 × 1080) or a social size (1080 ×
1350, 1080 × 1080, 1080 × 1920) shows each artboard at exactly that height, and
cuts off what is past it. Read the viewport from `design_read` and fit the page
to it.

## Lay out the canvas

Give each flow its own row, and each step of the flow its own column, so a
reviewer reads a flow left to right and compares flows top to bottom. Put a
variant of a screen in the next row, in the same column as the screen.

`design_read` returns each artboard's `row` and `column`. Pass `row` and
`column` to `design_add_artboard` to place a new artboard; without them it
follows the last artboard in its row. Call `design_move_artboard` to move one.
An artboard already in that cell moves right, with the artboards after it in
that row. `design_rename_artboard` changes an artboard's title, and
`design_remove_artboard` takes an artboard out of the design with its files.

## Create an artboard

Start from the project's tokens, typography, components and closest finished
screen. Use one artboard per screen or variant so the reviewer can compare
them on the canvas.

Call `design_add_artboard` with the design reference and an artboard title.
Use the artboard id and project-relative path returned by the tool.

```text
.cydonia/designs/{design}/{artboard}/index.html
```

Write `index.html` and its CSS, images and scripts in that artboard directory.
Use relative paths for those files. Keep entry metadata in the design tools.
To revise an existing artboard, edit the files at the path from `design_read`
so the artboard keeps its id.

## Check each artboard

Call `browser_screenshot` with the design reference in `design` and the id
from `design_read` in `artboard`. Inspect each screenshot at the design's
configured viewport before handing the work back. Exercise forms, menus and
other interactions with `browser_read`, `browser_inspect` and `browser_click`.
See `skill://browser/SKILL.md` for target fields and element numbers.
