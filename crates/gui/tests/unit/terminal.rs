use super::*;
use crate::model::{
    project::Machine,
    terminal::process::{Process, directory},
};
use bezel::gpui;
use futures::{StreamExt, channel::mpsc};
use portable_pty::{CommandBuilder, PtySize};
use std::{sync::mpsc as channel, time::Duration};

fn shell() -> (Process, mpsc::Receiver<Vec<u8>>) {
    let mut command = CommandBuilder::new("/bin/sh");
    command.arg("-i");
    command.env("ENV", "/dev/null");
    command.cwd("/private/tmp");
    Process::spawn(command).expect("open PTY")
}

fn collect(mut output: mpsc::Receiver<Vec<u8>>) -> channel::Receiver<Vec<u8>> {
    let (tx, rx) = channel::channel();
    std::thread::spawn(move || {
        let bytes = futures::executor::block_on(async {
            let mut bytes = Vec::new();
            while let Some(chunk) = output.next().await {
                bytes.extend(chunk);
            }
            bytes
        });
        let _ = tx.send(bytes);
    });
    rx
}

#[test]
fn shell_has_session_directory_terminal_environment_and_resizes() {
    let (shell, output) = shell();
    let output = collect(output);
    shell
        .master
        .resize(PtySize {
            rows: 37,
            cols: 101,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    shell
        .input
        .send(
            b"printf '\\nCWD:%s\\nTERM:%s\\nKITTY:%s\\n' \"$PWD\" \"$TERM\" \"$KITTY_WINDOW_ID\"; stty size; exit\n"
                .to_vec(),
        )
        .unwrap();
    let bytes = output
        .recv_timeout(Duration::from_secs(10))
        .expect("shell exits and closes output");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("CWD:/private/tmp\r\n"), "{text}");
    assert!(text.contains("TERM:xterm-256color\r\n"), "{text}");
    assert!(text.contains("KITTY:1\r\n"), "{text}");
    assert!(text.contains("37 101\r\n"), "{text}");
}

#[test]
fn dropping_shell_closes_its_output() {
    let (shell, output) = shell();
    let output = collect(output);
    drop(shell);
    output
        .recv_timeout(Duration::from_secs(10))
        .expect("dropping a session ends its shell");
}

#[gpui::test]
fn tabs_keep_shells_and_close_on_exit(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Dark, cx));
    let window = cx.add_window(|window, cx| {
        TerminalPanel::new(
            WeakEntity::new_invalid(),
            (Machine::Local, Path::new("/private/tmp")),
            |_| None,
            window,
            cx,
        )
    });
    let panel = window.root(cx).unwrap();
    let empty = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed = empty.clone();
    let _subscription =
        cx.update(|cx| cx.subscribe(&panel, move |_, _: &Empty, _| observed.set(true)));
    window
        .update(cx, |panel, window, cx| {
            let first = panel.tabs[0].terminal.clone();
            panel.add(window, cx);
            panel.add(window, cx);
            assert_eq!(panel.tabs.len(), 3);
            assert_eq!(panel.active(), 3);
            assert_eq!(panel.tabs[0].terminal, first);
            panel.close(2, window, cx);
            assert_eq!(panel.active(), 3);
            panel.close(3, window, cx);
            assert_eq!(panel.active(), 1);
            assert!(panel.focus_handle(cx).is_focused(window));
            first.update(cx, |_, cx| cx.emit(Exited));
        })
        .unwrap();
    cx.run_until_parked();
    assert!(empty.get());
    panel.read_with(cx, |panel, _| assert!(panel.tabs.is_empty()));
}

#[gpui::test]
fn background_exit_preserves_active_tab_and_focus(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Dark, cx));
    let window = cx.add_window(|window, cx| {
        TerminalPanel::new(
            WeakEntity::new_invalid(),
            (Machine::Local, Path::new("/private/tmp")),
            |_| None,
            window,
            cx,
        )
    });
    window
        .update(cx, |panel, window, cx| {
            panel.add(window, cx);
            let background = panel.tabs[0].terminal.clone();
            background.update(cx, |_, cx| cx.emit(Exited));
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |panel, window, cx| {
            assert_eq!(panel.tabs.len(), 1);
            assert_eq!(panel.active(), 2);
            assert!(panel.focus_handle(cx).is_focused(window));
            let elsewhere = cx.focus_handle();
            window.focus(&elsewhere, cx);
            panel.add(window, cx);
            window.focus(&elsewhere, cx);
            panel.close(3, window, cx);
            assert!(elsewhere.is_focused(window));
        })
        .unwrap();
}

#[test]
fn directory_labels_use_the_current_folder_name() {
    for (directory, expected) in [
        ("/work/project", "project"),
        ("/work/project/src", "src"),
        ("/work/project/src/ui", "ui"),
        ("/work/project-other", "project-other"),
        ("/tmp", "tmp"),
        ("/", "/"),
    ] {
        assert_eq!(directory_label(Path::new(directory)), expected);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn directory_tracking_reads_the_shell_after_cd() {
    use std::{
        io::BufRead,
        process::{Command, Stdio},
    };
    let mut child = Command::new("/bin/sh")
        .args(["-c", "cd / && printf 'ready\\n'; read value"])
        .current_dir("/tmp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    let directory = directory(child.id());
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(ready, "ready\n");
    assert_eq!(directory.as_deref(), Some(Path::new("/")));
}

#[gpui::test]
fn command_w_closes_bottom_tabs_and_emits_empty_for_the_last(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        Theme::install(bezel::theme::Appearance::Dark, cx);
        crate::view::keymap::bind_all(&crate::model::settings::Shortcuts::default(), cx);
    });
    let window = cx.add_window(|window, cx| {
        TerminalPanel::new(
            WeakEntity::new_invalid(),
            (Machine::Local, Path::new("/private/tmp")),
            |_| None,
            window,
            cx,
        )
    });
    window
        .update(cx, |panel, window, cx| panel.add(window, cx))
        .unwrap();
    let panel = window.root(cx).unwrap();
    let empty = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed = empty.clone();
    let _watch = cx.update(|cx| cx.subscribe(&panel, move |_, _: &Empty, _| observed.set(true)));
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(px(600.), px(240.)));
    visual.run_until_parked();
    visual.simulate_keystrokes("cmd-w");
    window
        .update(&mut visual, |panel, window, cx| {
            assert_eq!(panel.tabs.len(), 1);
            assert_eq!(panel.active(), 1);
            assert!(panel.focus_handle(cx).is_focused(window));
        })
        .unwrap();
    assert!(!empty.get());
    visual.simulate_keystrokes("cmd-w");
    assert!(empty.get());
    window
        .update(&mut visual, |panel, _, _| assert!(panel.tabs.is_empty()))
        .unwrap();
}

#[gpui::test]
fn copy_terminal_selection_takes_priority_over_transcript(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        Theme::install(bezel::theme::Appearance::Light, cx);
        crate::view::keymap::bind_all(&crate::model::settings::Shortcuts::default(), cx);
    });
    let view = cx.new(|cx| Terminal::new(Machine::Local, Path::new("/private/tmp"), cx));
    let window = cx.add_window(|window, cx| {
        window.focus(&view.focus_handle(cx), cx);
        crate::view::clipboard_tests::CopyRoot(view.clone().into())
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    view.update(&mut visual, |view, cx| {
        view.buffer
            .update(cx, |buffer, cx| buffer.feed(b"terminal text", cx));
        let grid = view.geometry.unwrap();
        view.select(
            grid.origin + gpui::point(px(0.), px(grid.line_h / 2.)),
            Some(SelectionType::Simple),
            cx,
        );
        view.select(
            grid.origin + gpui::point(px(grid.cell_w * 13.), px(grid.line_h / 2.)),
            None,
            cx,
        );
        assert_eq!(
            view.buffer.read(cx).emulator.selection_text().as_deref(),
            Some("terminal text")
        );
        cx.notify();
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("cmd-c");
    visual.run_until_parked();
    visual.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("terminal text")
        );
    });
}

#[gpui::test]
fn cmd_t_adds_a_focused_tab_in_the_bottom_panel(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        Theme::install(bezel::theme::Appearance::Dark, cx);
        crate::view::keymap::bind_all(&crate::model::settings::Shortcuts::default(), cx);
    });
    let window = cx.add_window(|window, cx| {
        TerminalPanel::new(
            WeakEntity::new_invalid(),
            (Machine::Local, &std::env::temp_dir()),
            |_| None,
            window,
            cx,
        )
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for count in [2, 3] {
        visual.simulate_keystrokes("cmd-t");
        visual.run_until_parked();
        window
            .update(&mut visual, |panel, window, cx| {
                assert_eq!(panel.tabs.len(), count);
                assert!(panel.focus_handle(cx).is_focused(window));
            })
            .unwrap();
    }
}

/// A terminal with a measured grid, and no shell behind it.
fn measured(cx: &mut gpui::TestAppContext) -> (Entity<Terminal>, gpui::VisualTestContext) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Dark, cx));
    let view = cx.new(|cx| Terminal::new(Machine::Local, Path::new("/private/tmp"), cx));
    let window = cx.add_window({
        let view = view.clone();
        |window, cx| {
            window.focus(&view.focus_handle(cx), cx);
            crate::view::clipboard_tests::CopyRoot(view.into())
        }
    });
    let visual = gpui::VisualTestContext::from_window(window.into(), cx);
    (view, visual)
}

#[gpui::test]
fn a_tracking_program_takes_the_pointer_unless_shift_is_held(cx: &mut gpui::TestAppContext) {
    let (view, mut visual) = measured(cx);
    view.update(&mut visual, |view, cx| {
        view.buffer
            .update(cx, |buffer, cx| buffer.feed(b"\x1b[?1000h\x1b[?1006h", cx));
        let grid = view.geometry.unwrap();
        let at = grid.origin + gpui::point(px(grid.cell_w * 2.), px(grid.line_h / 2.));
        assert!(view.report(
            MouseAction::Press(MouseButton::Left),
            at,
            &gpui::Modifiers::none(),
            cx
        ));
        assert!(!view.report(
            MouseAction::Press(MouseButton::Left),
            at,
            &gpui::Modifiers::shift(),
            cx
        ));
        // A program that asked for clicks alone is not told about a bare move.
        assert!(!view.report(MouseAction::Motion(None), at, &gpui::Modifiers::none(), cx));
    });
}

#[gpui::test]
fn a_press_becomes_a_selection_only_past_the_drag_threshold(cx: &mut gpui::TestAppContext) {
    let (view, mut visual) = measured(cx);
    let grid = view.update(&mut visual, |view, cx| {
        view.buffer
            .update(cx, |buffer, cx| buffer.feed(b"terminal text", cx));
        cx.notify();
        view.geometry.unwrap()
    });
    visual.run_until_parked();
    let row = px(grid.line_h / 2.);
    let start = grid.origin + gpui::point(px(0.), row);
    visual.simulate_mouse_move(start, None, gpui::Modifiers::none());
    visual.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: start,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    visual.simulate_mouse_move(
        start + gpui::point(px(1.), px(0.)),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::none(),
    );
    view.read_with(&visual, |view, cx| {
        assert!(!view.selecting);
        assert_eq!(view.buffer.read(cx).emulator.selection_text(), None);
    });
    visual.simulate_mouse_move(
        grid.origin + gpui::point(px(grid.cell_w * 13.), row),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::none(),
    );
    view.read_with(&visual, |view, cx| {
        assert_eq!(
            view.buffer.read(cx).emulator.selection_text().as_deref(),
            Some("terminal text")
        );
    });
}

/// Run the platform's side of text input on the focused terminal.
#[cfg(unix)]
fn input(
    view: &Entity<Terminal>,
    cx: &mut gpui::VisualTestContext,
    act: impl FnOnce(&mut ime::TerminalInput, &mut Window, &mut App),
) {
    let mut handler = ime::TerminalInput(view.clone());
    cx.update(|window, cx| act(&mut handler, window, cx));
    cx.run_until_parked();
}

#[cfg(unix)]
#[gpui::test]
fn composed_text_reaches_the_program_only_once_committed(cx: &mut gpui::TestAppContext) {
    use bezel::gpui::InputHandler as _;

    // The program's output wakes the pump from a thread of its own.
    cx.executor().allow_parking();
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Dark, cx));
    let launch = protocol::agent::Interactive {
        command: "/bin/cat".into(),
        args: Vec::new(),
        env: Default::default(),
    };
    let buffer = cx.new(|cx| Buffer::agent(Machine::Local, Path::new("/tmp"), Some(&launch), cx));
    let view = cx.new(|cx| Terminal::for_buffer(buffer, cx));
    let window = cx.add_window({
        let view = view.clone();
        |window, cx| {
            window.focus(&view.focus_handle(cx), cx);
            crate::view::clipboard_tests::CopyRoot(view.into())
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();

    input(&view, &mut visual, |handler, window, cx| {
        handler.replace_and_mark_text_in_range(None, "ni hao", None, window, cx);
        assert_eq!(handler.marked_text_range(window, cx), Some(0..6));
        assert!(handler.bounds_for_range(0..0, window, cx).is_some());
    });
    input(&view, &mut visual, |handler, window, cx| {
        handler.replace_text_in_range(None, "你好", window, cx);
        assert_eq!(handler.marked_text_range(window, cx), None);
        // The control character of a chord the terminal left alone.
        handler.replace_text_in_range(None, "\u{3}", window, cx);
    });
    // Plain text goes through the platform's text input, and arrives once.
    visual.simulate_keystrokes("a b");

    let screen = |cx: &mut gpui::VisualTestContext| {
        view.read_with(cx, |view, cx| {
            view.buffer
                .read(cx)
                .emulator
                .lines()
                .iter()
                .flatten()
                .map(|cell| cell.ch)
                .filter(|ch| !ch.is_whitespace() && *ch != '\0')
                .collect::<String>()
        })
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !screen(&mut visual).ends_with('b') && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
    }
    assert_eq!(screen(&mut visual), "你好ab");
}
