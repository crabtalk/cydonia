---
title: Keyboard
description: The default chords, and how to change one.
---

## Defaults

| Command | Chord | Key in `settings.toml` |
| --- | --- | --- |
| Settings… | ⌘, | `open_settings` |
| New Session | ⌘N | `new_session` |
| Choose Agent… | ⌥⌘N | `new_session_next` |
| New Tab | ⌘T | `new_tab` |
| New Article | ⌘⇧A | `new_article` |
| New Board | ⌘⇧B | `new_board` |
| New Design | ⌘⇧D | `new_design` |
| New Table | — | `new_table` |
| Open Project… | ⌘O | `open_project` |
| Close Project | — | `close_project` |
| Toggle Sidebar | ⌘B | `toggle_sidebar` |
| Toggle Terminal | ⌘J | `toggle_terminal` |
| Toggle Right Panel | ⌘L | `toggle_changes` |
| Open Files | ⌘⇧F | `open_files` |
| Open Review | ⌥⌘G | `open_review` |
| Next Entry | ⌃⇥ | `next_entry` |
| Previous Entry | ⇧⌃⇥ | `prev_entry` |
| Back | ⌘[ | `go_back` |
| Forward | ⌘] | `go_forward` |
| Plain Text | ⌘E | `plain_text` |
| Outline | ⌥⌘O | `outline` |
| Search | ⌘K | `search` |
| Find | ⌘F | `find_card` |
| Find Next | ⌘G | `find_next` |
| Find Previous | ⌘⇧G | `find_prev` |

The commands without a chord are reachable from the menu. ⌘W closes a tab in a
space.

A press in a pane gives it the focus, and Esc gives the focus back to the window; the terminal, an article's editor and the composer take Esc themselves. While the focus is in a pane holding a stack, ⌃⇥ and ⇧⌃⇥ step through the stack. Anywhere else they step through the tabs ⌘1–9 pick: the window's tabs, or with **Spaces in sidebar** on the spaces, in the order the sidebar lists them. A tab brought forward from the keyboard takes the focus into its pane, as a press on it does.

A film in front has keys of its own: Escape lets go of what is selected in it,
Space plays and pauses it, ← and → step a frame, and Delete takes out the
caption or the sound selected.

## Changing one

**Settings › Shortcuts** records a chord rather than taking it typed, so what
lands in the file is what the keyboard actually sends. While a row is recording
the app answers to nothing at all.

The same keys can be written by hand under `[shortcuts]`, using the command key
from the table above:

```toml
[shortcuts]
new_article = "cmd-shift-n"
```

## Activate

One key on that page is not a command. `activate` is registered with macOS and
brings Cydonia forward from inside whatever else you are using:

```toml
[shortcuts]
activate = "alt-space"
```

A key claimed across the whole desktop is one to be asked for, so a fresh
install claims none.

## Emacs movement

```toml
[shortcuts]
emacs = true
```

Adds ⌥B and ⌥F word movement, and ⌥D word deletion, in every text field.
