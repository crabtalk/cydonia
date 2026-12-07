//! The keymap, put together in one place.
//!
//! Every chord the app answers to arrives here: bezel's own defaults for the
//! fields and the editor, this crate's context-scoped keys, and last the
//! commands a person may move — see [`Command`].
//!
//! Last is what makes them movable. gpui breaks a tie between two bindings on
//! the same chord by insertion order, so a command bound after bezel's
//! defaults wins the chord from them; and [`bind_all`] clears the keymap
//! before it runs, so a rebind is this list assembled again rather than a
//! patch laid over what was already there. `gpui::NoAction` would have been
//! the smaller move and is the wrong one: bound app-wide it takes the chord
//! from the editor too, which is the opposite of what freeing ⌘B is for.
//!
//! A rebind goes through [`rebind`] and not through [`bind_all`] alone,
//! because the menu bar holds its own copy of every equivalent — see
//! [`menubar::refresh`].

use crate::{
    model::settings::Shortcuts,
    view::{
        article::{self, ToggleOutline, TogglePlainText},
        board,
        board::info,
        component::{composer, ribbon},
        kit::entry_picker,
        pane::find::{FindCard, FindNext, FindPrev},
        table,
        window::{
            menubar,
            root::{
                self, ChooseAgent, CloseProject, GoBack, GoForward, InstallApp, LoadApp,
                NewArticle, NewBoard, NewDesign, NewSession, NewTable, NextEntry, OpenFiles,
                OpenProject, OpenReview, OpenSettings, PrevEntry, ToggleChanges, ToggleSidebar,
                ToggleTerminal,
            },
        },
    },
};
use bezel::{
    gpui::{
        Action, App, DummyKeyboardMapper, KeyBinding, KeyBindingContextPredicate,
        KeybindingKeystroke, Keystroke, OperatingSystem, SharedString,
    },
    ui::{combobox, focus, input, keys},
};

pub mod hotkey;

const NATIVE: bool = cfg!(target_os = "macos");

/// The context an app-wide chord is bound in. Off macOS the secondary modifier
/// is `ctrl`, and a shell reads every `ctrl` letter, so there a focused
/// terminal keeps the keystroke.
pub(crate) const GLOBAL: Option<&str> = match NATIVE {
    true => None,
    false => Some("!CydoniaTerminal"),
};

/// One command whose chord is the reader's to choose.
///
/// Named rather than reached as a field, so the settings section can list them
/// and one writer can put any of them in the file — the shape
/// [`crate::model::settings::Feature`] already uses.
///
/// What is *not* here is as decided as what is. The context-scoped keys —
/// `enter` in a card, `escape` in a dialog — cannot go on the menu bar at all
/// (see [`menubar`]) and are the surface's grammar rather than a preference.
/// ⌘Q, ⌘W, ⌘H and ⌘M are where macOS puts them for every app, and an app that
/// let you move them would be the only one you had to remember.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    OpenSettings,
    NewSession,
    ChooseAgent,
    NewTab,
    NewBoard,
    NewArticle,
    NewDesign,
    NewTable,
    InstallApp,
    LoadApp,
    OpenProject,
    CloseProject,
    ToggleSidebar,
    ToggleTerminal,
    ToggleChanges,
    OpenFiles,
    OpenReview,
    NextEntry,
    PrevEntry,
    PlainText,
    Outline,
    FindCard,
    FindNext,
    FindPrev,
    Search,
    GoBack,
    GoForward,
}

/// Which menu a command is reached by, so the section is read in the order the
/// bar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    App,
    File,
    View,
}

impl Menu {
    pub const ALL: [Self; 3] = [Self::App, Self::File, Self::View];

    pub fn title(self) -> &'static str {
        match self {
            // The menu's own name, which a bundle takes from `CFBundleName`.
            Self::App => "cydonia",
            Self::File => "File",
            Self::View => "View",
        }
    }
}

impl Command {
    pub const ALL: [Self; 27] = [
        Self::OpenSettings,
        Self::NewSession,
        Self::ChooseAgent,
        Self::NewTab,
        Self::NewBoard,
        Self::NewArticle,
        Self::NewDesign,
        Self::NewTable,
        Self::InstallApp,
        Self::LoadApp,
        Self::OpenProject,
        Self::CloseProject,
        Self::ToggleSidebar,
        Self::ToggleTerminal,
        Self::ToggleChanges,
        Self::OpenFiles,
        Self::OpenReview,
        Self::NextEntry,
        Self::PrevEntry,
        Self::PlainText,
        Self::Outline,
        Self::FindCard,
        Self::FindNext,
        Self::FindPrev,
        Self::Search,
        Self::GoBack,
        Self::GoForward,
    ];

    /// The key it is written under, inside `[shortcuts]`.
    pub fn key(self) -> &'static str {
        match self {
            Self::OpenSettings => "open_settings",
            Self::NewSession => "new_session",
            // Written before ⌥⌘N opened the palette; the override still binds it.
            Self::ChooseAgent => "new_session_next",
            Self::NewTab => "new_tab",
            Self::NewBoard => "new_board",
            Self::NewArticle => "new_article",
            Self::NewDesign => "new_design",
            Self::NewTable => "new_table",
            Self::InstallApp => "install_app",
            Self::LoadApp => "load_app",
            Self::OpenProject => "open_project",
            Self::CloseProject => "close_project",
            Self::ToggleSidebar => "toggle_sidebar",
            Self::ToggleTerminal => "toggle_terminal",
            Self::ToggleChanges => "toggle_changes",
            Self::OpenFiles => "open_files",
            Self::OpenReview => "open_review",
            Self::NextEntry => "next_entry",
            Self::PrevEntry => "prev_entry",
            Self::PlainText => "plain_text",
            Self::Outline => "outline",
            Self::FindCard => "find_card",
            Self::FindNext => "find_next",
            Self::FindPrev => "find_prev",
            Self::Search => "search",
            Self::GoBack => "go_back",
            Self::GoForward => "go_forward",
        }
    }

    /// What the menu bar calls it, so the two lists name one thing.
    pub fn title(self) -> &'static str {
        match self {
            Self::OpenSettings => "Settings…",
            Self::NewSession => "New Session",
            Self::ChooseAgent => "Choose Agent…",
            Self::NewTab => "New Tab",
            Self::NewBoard => "New Board",
            Self::NewArticle => "New Article",
            Self::NewDesign => "New Design",
            Self::NewTable => "New Table",
            Self::InstallApp => "Install App…",
            Self::LoadApp => "Load App from Folder…",
            Self::OpenProject => "Open Project…",
            Self::CloseProject => "Close Project",
            Self::ToggleSidebar => "Toggle Sidebar",
            Self::ToggleTerminal => "Toggle Terminal",
            Self::ToggleChanges => "Toggle Right Panel",
            Self::OpenFiles => "Open Files",
            Self::OpenReview => "Open Review",
            Self::NextEntry => "Next Entry",
            Self::PrevEntry => "Previous Entry",
            Self::PlainText => "Plain Text",
            Self::Outline => "Outline",
            Self::FindCard => "Find",
            Self::FindNext => "Find Next",
            Self::FindPrev => "Find Previous",
            Self::Search => "Search",
            Self::GoBack => "Back",
            Self::GoForward => "Forward",
        }
    }

    pub fn menu(self) -> Menu {
        match self {
            Self::OpenSettings => Menu::App,
            Self::NewSession
            | Self::ChooseAgent
            | Self::NewTab
            | Self::NewBoard
            | Self::NewArticle
            | Self::NewDesign
            | Self::NewTable
            | Self::InstallApp
            | Self::LoadApp
            | Self::OpenProject
            | Self::CloseProject => Menu::File,
            Self::ToggleTerminal
            | Self::ToggleChanges
            | Self::OpenFiles
            | Self::OpenReview
            | Self::ToggleSidebar
            | Self::NextEntry
            | Self::PrevEntry
            | Self::PlainText
            | Self::Outline
            | Self::FindCard
            | Self::FindNext
            | Self::FindPrev
            | Self::Search
            | Self::GoBack
            | Self::GoForward => Menu::View,
        }
    }

    /// The chord it ships with, where it ships with one.
    pub fn default(self) -> Option<&'static str> {
        Some(match self {
            // What macOS binds Preferences to in every other app.
            Self::OpenSettings => "secondary-,",
            Self::NewSession => "secondary-n",
            // ⌘N with a choice of agent.
            Self::ChooseAgent => "alt-secondary-n",
            // What every browser opens a tab on.
            Self::NewTab => "secondary-t",
            Self::NewArticle => "secondary-shift-a",
            Self::NewBoard => "secondary-shift-b",
            Self::NewDesign => "secondary-shift-d",
            Self::NewTable | Self::InstallApp | Self::LoadApp | Self::CloseProject => return None,
            // Nothing: ⌃⇥ and ⇧⌃⇥ are what step between entries, and they are
            // bound where nothing can name them — see [`root::bindings`]. A
            // second default would go in the menu as a key equivalent, and an
            // equivalent is claimed by AppKit before the window is offered the
            // chord (user report: the pair drawn here did nothing at all).
            Self::NextEntry | Self::PrevEntry => return None,
            Self::OpenProject => "secondary-o",
            // What every app with a sidebar binds it to.
            Self::ToggleSidebar => "secondary-b",
            Self::ToggleTerminal => "secondary-j",
            Self::ToggleChanges => "secondary-l",
            Self::OpenFiles => "secondary-shift-f",
            Self::OpenReview => "alt-secondary-g",
            Self::PlainText => "secondary-e",
            Self::Outline => "alt-secondary-o",
            Self::FindCard => "secondary-f",
            Self::FindNext => "secondary-g",
            Self::FindPrev => "secondary-shift-g",
            Self::Search => "secondary-k",
            // What every browser and editor steps through its history on.
            Self::GoBack => "secondary-[",
            Self::GoForward => "secondary-]",
        })
    }

    /// The binding this command answers to, or nothing where it answers to no
    /// chord at all.
    fn binding(self, chord: Option<&str>, cx: &App) -> Option<KeyBinding> {
        let chord = chord?;
        let context = GLOBAL;
        let (action, context): (Box<dyn Action>, _) = match self {
            Self::OpenSettings => (Box::new(OpenSettings), context),
            Self::NewSession => (Box::new(NewSession), context),
            Self::ChooseAgent => (Box::new(ChooseAgent), context),
            // Everywhere but the right and bottom panels, which hold ⌘T for a
            // shell of their own.
            Self::NewTab => (
                Box::new(super::modals::palette::NewTab),
                Some(match NATIVE {
                    true => "!SessionPanel && !BottomTerminalPanel",
                    false => "!SessionPanel && !BottomTerminalPanel && !CydoniaTerminal",
                }),
            ),
            Self::NewBoard => (Box::new(NewBoard), context),
            Self::NewArticle => (Box::new(NewArticle), context),
            Self::NewDesign => (Box::new(NewDesign), context),
            Self::NewTable => (Box::new(NewTable), context),
            Self::InstallApp => (Box::new(InstallApp), context),
            Self::LoadApp => (Box::new(LoadApp), context),
            Self::OpenProject => (Box::new(OpenProject), context),
            Self::CloseProject => (Box::new(CloseProject), context),
            Self::ToggleSidebar => (Box::new(ToggleSidebar), context),
            Self::ToggleTerminal => (Box::new(ToggleTerminal), context),
            Self::ToggleChanges => (Box::new(ToggleChanges), context),
            Self::OpenFiles => (Box::new(OpenFiles), context),
            Self::OpenReview => (Box::new(OpenReview), context),
            Self::NextEntry => (Box::new(NextEntry), context),
            Self::PrevEntry => (Box::new(PrevEntry), context),
            Self::GoBack => (Box::new(GoBack), context),
            Self::GoForward => (Box::new(GoForward), context),
            Self::PlainText => (Box::new(TogglePlainText), context),
            Self::Outline => (Box::new(ToggleOutline), context),
            Self::FindNext => (Box::new(FindNext), context),
            Self::FindPrev => (Box::new(FindPrev), context),
            // Everywhere but the files panel, which holds ⌘F for its own
            // filter — see [`bind_all`]. Scoped rather than left app-wide
            // because commands are bound last and would take the chord from
            // it.
            Self::Search => (Box::new(super::modals::palette::ToggleSearch), context),
            Self::FindCard => (
                Box::new(FindCard),
                Some(match NATIVE {
                    true => "!SessionPanel",
                    false => "!SessionPanel && !CydoniaTerminal",
                }),
            ),
        };
        KeyBinding::load(
            chord,
            action,
            context.map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .ok()
    }
}

/// `mac` on macOS, `other` everywhere else.
pub(crate) const fn platform(mac: &'static str, other: &'static str) -> &'static str {
    match NATIVE {
        true => mac,
        false => other,
    }
}

/// What `command` answers to right now: what the file says, or its default
/// where the file says nothing.
///
/// An empty string is how the file says *nothing at all* — the way to take a
/// default away, which absence cannot express because absence is the default.
/// A chord that does not parse is treated the same as one nobody wrote: the
/// line stays in the file where it can be seen and fixed, and the command
/// keeps working in the meantime.
pub fn chord(command: Command, shortcuts: &Shortcuts) -> Option<&str> {
    match shortcuts.get(command.key()) {
        Some("") => None,
        Some(chord) if Chord::parse(chord, OperatingSystem::Unknown).is_some() => Some(chord),
        Some(_) | None => command.default(),
    }
}

/// A chord as the keymap file writes it: one or more keystrokes, separated by
/// spaces. Equal chords name the same keystrokes: `secondary-b` and `ctrl-b`
/// are one chord off macOS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord(Vec<Keystroke>);

impl Chord {
    /// Nothing where any stroke does not parse, or there is none.
    pub fn parse(text: &str, os: OperatingSystem) -> Option<Self> {
        let strokes = text
            .split_whitespace()
            .map(|stroke| Keystroke::parse_with_os(stroke, os).ok())
            .collect::<Option<Vec<_>>>()?;
        (!strokes.is_empty()).then_some(Self(strokes))
    }

    pub fn strokes(&self) -> &[Keystroke] {
        &self.0
    }

    /// How the chord is written on screen: `cmd-shift-b` as ⇧⌘B.
    pub fn glyphs(&self, cx: &App) -> SharedString {
        let strokes = self
            .0
            .iter()
            .map(|stroke| {
                KeybindingKeystroke::new_with_mapper(stroke.clone(), false, &DummyKeyboardMapper)
            })
            .collect::<Vec<_>>();
        keys::format(&strokes, cx)
    }
}

/// How a command's chord is written on screen right now, for a control that
/// names it — a tooltip, a menu row.
///
/// Read off the same table [`bind_all`] is built from, so a label cannot drift
/// from the chord that fires: a control with its chord typed beside it goes on
/// saying ⌘B long after ⌘B was moved.
pub fn label(command: Command, shortcuts: &Shortcuts, cx: &App) -> Option<SharedString> {
    Some(Chord::parse(chord(command, shortcuts)?, cx.platform_info().os)?.glyphs(cx))
}

/// The commands that already answer to `chord`, minus `mine`.
///
/// One chord on two commands is not an error the keymap reports — the later
/// binding simply wins and the earlier one goes quiet — so the section has to
/// ask before it writes.
pub fn claimed(
    wanted: &Chord,
    mine: Command,
    shortcuts: &Shortcuts,
    os: OperatingSystem,
) -> Vec<Command> {
    Command::ALL
        .into_iter()
        .filter(|&command| {
            command != mine
                && chord(command, shortcuts)
                    .and_then(|text| Chord::parse(text, os))
                    .as_ref()
                    == Some(wanted)
        })
        .collect()
}

/// Optional word shortcuts, scoped to editable text.
fn emacs_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("alt-b", input::WordLeft, Some(input::KEY_CONTEXT)),
        KeyBinding::new("alt-f", input::WordRight, Some(input::KEY_CONTEXT)),
        KeyBinding::new(
            "alt-shift-b",
            input::SelectWordLeft,
            Some(input::KEY_CONTEXT),
        ),
        KeyBinding::new(
            "alt-shift-f",
            input::SelectWordRight,
            Some(input::KEY_CONTEXT),
        ),
        KeyBinding::new("alt-d", input::DeleteWordRight, Some(input::KEY_CONTEXT)),
        KeyBinding::new("alt-b", editor::keys::WordLeft, Some(editor::CONTEXT)),
        KeyBinding::new("alt-f", editor::keys::WordRight, Some(editor::CONTEXT)),
        KeyBinding::new(
            "alt-shift-b",
            editor::keys::SelectWordLeft,
            Some(editor::CONTEXT),
        ),
        KeyBinding::new(
            "alt-shift-f",
            editor::keys::SelectWordRight,
            Some(editor::CONTEXT),
        ),
        KeyBinding::new(
            "alt-d",
            editor::keys::DeleteWordRight,
            Some(editor::CONTEXT),
        ),
    ]
}

/// Put the whole keymap in, from bezel's defaults up to the commands.
///
/// Cleared first, so calling it twice leaves the same keymap as calling it
/// once — which is what makes a rebind possible without a restart.
pub fn bind_all(shortcuts: &Shortcuts, cx: &mut App) {
    cx.clear_key_bindings();
    // bezel's, which this crate has rather than takes: `init` on each of them
    // is this same list bound, and going through the data is what lets a
    // command below win a chord one of them holds.
    cx.bind_keys(input::bindings());
    cx.bind_keys(combobox::bindings());
    cx.bind_keys(bezel::ui::multi_select::bindings());
    cx.bind_keys(bezel::ui::menu::bindings());
    cx.bind_keys(focus::bindings());
    cx.bind_keys(editor::keys::bindings(cx));
    if shortcuts.emacs {
        cx.bind_keys(emacs_bindings());
    }
    cx.bind_keys(canvas::keys::bindings(cx));
    // The app's own, every one of them scoped to a surface.
    cx.bind_keys(article::bindings());
    cx.bind_keys(board::bindings());
    cx.bind_keys(super::pane::drawer::bindings());
    #[cfg(not(target_os = "linux"))]
    cx.bind_keys(super::component::browser::bindings(cx));
    cx.bind_keys(crate::view::design::bindings());
    cx.bind_keys(crate::view::canvas::bindings());
    cx.bind_keys(super::pane::find::bindings());
    cx.bind_keys(super::modals::palette::bindings(cx));
    cx.bind_keys(entry_picker::bindings());
    cx.bind_keys(composer::bindings());
    cx.bind_keys(super::modals::new_board::bindings());
    #[cfg(unix)]
    cx.bind_keys(super::modals::new_machine::bindings());
    #[cfg(unix)]
    cx.bind_keys(super::modals::askpass::bindings());
    #[cfg(unix)]
    cx.bind_keys(super::modals::remote_folder::bindings());
    cx.bind_keys(super::modals::install_app::bindings());
    cx.bind_keys(super::modals::agent::bindings());
    cx.bind_keys(super::modals::team::bindings());
    cx.bind_keys(super::kit::rename::bindings());
    cx.bind_keys(super::window::modal::bindings());
    cx.bind_keys(info::bindings());
    cx.bind_keys(ribbon::bindings());
    cx.bind_keys(table::bindings());
    cx.bind_keys(crate::view::component::terminal::bindings(cx));
    cx.bind_keys([
        KeyBinding::load(
            "secondary-f",
            Box::new(super::component::files::ToggleFilter),
            Some(platform("SessionPanel", "SessionPanel && !CydoniaTerminal")).map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary-p",
            Box::new(super::component::panel::OpenFile),
            Some(platform("SessionPanel", "SessionPanel && !CydoniaTerminal")).map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::new(
            platform("cmd-w", "ctrl-shift-w"),
            super::component::panel::CloseTab,
            Some("SessionPanel || BottomTerminalPanel"),
        ),
        KeyBinding::new(
            platform("cmd-t", "ctrl-shift-t"),
            super::component::panel::NewTerminal,
            Some("SessionPanel || BottomTerminalPanel"),
        ),
        // The chord that steps between entries everywhere else steps between
        // tabs here — see [`root::bindings`], whose binding this shadows while
        // a panel holds the focus. `cmd-tab` is the system's and never reaches
        // an app; the terminal makes no bytes of `ctrl-tab`, so a shell under
        // the pointer does not eat it either.
        KeyBinding::new(
            "ctrl-tab",
            super::component::panel::NextTab,
            Some("SessionPanel || BottomTerminalPanel"),
        ),
        KeyBinding::new(
            "ctrl-shift-tab",
            super::component::panel::PrevTab,
            Some("SessionPanel || BottomTerminalPanel"),
        ),
        KeyBinding::load(
            "secondary-s",
            Box::new(super::component::file::Save),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary-c",
            Box::new(input::Copy),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary-a",
            Box::new(input::SelectAll),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary-=",
            Box::new(super::component::file::IncreaseTextSize),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary-+",
            Box::new(super::component::file::IncreaseTextSize),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary-shift-=",
            Box::new(super::component::file::IncreaseTextSize),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary--",
            Box::new(super::component::file::DecreaseTextSize),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::load(
            "secondary-0",
            Box::new(super::component::file::ResetTextSize),
            Some("FileEditor").map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
    ]);
    cx.bind_keys(root::bindings(cx));
    cx.bind_keys(menubar::bindings());
    // Last, and the only ones the reader can move.
    cx.bind_keys(
        Command::ALL
            .into_iter()
            .filter_map(|command| command.binding(chord(command, shortcuts), cx))
            .collect::<Vec<_>>(),
    );
}

/// Assemble the keymap again and hand the menu bar what it now says.
///
/// The second half is not decoration. AppKit holds the key equivalent it was
/// given and claims the chord before gpui is offered it, so a rebind that left
/// the menus alone would leave the old chord firing and the new one dead.
pub fn rebind(shortcuts: &Shortcuts, cx: &mut App) {
    bind_all(shortcuts, cx);
    menubar::refresh(cx);
}
