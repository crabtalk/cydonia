//! The menu bar: the tree, the commands only it names, and the wiring that
//! decides which of them are live. macOS hangs the tree on the system bar; off
//! macOS it has no surface of its own, and the search palette lists its
//! commands — see [`commands`].
//!
//! An item carries an action and a name, never a shortcut. `set_menus` reads
//! the equivalent off the keymap, so [`crate::view::keymap`] stays the one
//! place a chord is written — at the price of two rules:
//!
//! * the keymap is bound before this module runs, or an item is built for an
//!   action whose binding is not registered yet and shows no shortcut at all;
//! * an action bound inside a key context does not belong here. AppKit claims
//!   a key equivalent before gpui sees the keystroke and dispatches it straight
//!   at the focused path with the context unread, so an item for the composer's
//!   `enter` would make `enter` mean "send" in every field in the app.
//!
//! Which items are live is not written here either. macOS validates each one
//! against [`bezel::gpui::App::is_action_available`] on every open and before
//! every key equivalent, so an item greys itself exactly when nothing in the
//! focused path handles its action — which is what [`Cydonia::commands`] is
//! for, and why a greyed item's shortcut still reaches the keymap underneath.
//! The in-window menu asks [`bezel::gpui::Window::is_action_available`] the
//! same question each time it opens.

use crate::{
    model::{host::Host, project::Machine, settings, update},
    view::{
        article::{ToggleOutline, TogglePlainText},
        keymap,
        window::root::{
            ChooseAgent, CloseProject, Cydonia, EditAgent, ImportCanvas, InstallApp, LoadApp,
            NewArticle, NewBoard, NewCanvas, NewDesign, NewSession, NewSessionAs, NewTable,
            NextEntry, OpenProject, OpenSettings, PrevEntry, ToggleChanges, ToggleSidebar,
            ToggleTerminal, WhatsNew,
        },
    },
};
use artifact::kind::Kind;
use bezel::{
    gpui::{
        self, App, Context, Div, Global, KeyBinding, Menu, MenuItem, OsAction, OwnedMenu,
        OwnedMenuItem, Window, actions, prelude::*,
    },
    ui::input,
};
use std::path::PathBuf;

/// Whether the tree hangs on the system bar.
const NATIVE: bool = cfg!(target_os = "macos");

/// File's submenu of agents to start a session as.
pub(crate) const NEW_SESSION_AS: &str = "New Session As";

/// The open projects no agent works in, which File's New Session As offers to
/// make one for. Set by the window, which sees them change.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Agentless(pub Vec<(Machine, PathBuf)>);

impl Global for Agentless {}

actions!(
    cydonia,
    [
        CheckForUpdates,
        CloseWindow,
        Hide,
        HideOthers,
        Minimize,
        Quit,
        ShowAll,
        ToggleFullScreen,
        Zoom
    ]
);

/// The window and application chords, which are not the reader's to move: they
/// are where macOS puts them for every app, and an app that let you move them
/// would be the only one you had to remember. Bound at all because a nib gives
/// an app these and there is no nib here — an item whose action nothing has
/// bound shows no shortcut and answers to none, ⌘Q included.
pub fn bindings() -> Vec<KeyBinding> {
    if !NATIVE {
        return vec![
            KeyBinding::new("ctrl-q", Quit, keymap::GLOBAL),
            KeyBinding::new("ctrl-w", CloseWindow, keymap::GLOBAL),
            KeyBinding::new("f11", ToggleFullScreen, None),
        ];
    }
    vec![
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
    ]
}

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
    cx.on_action(|_: &Hide, cx: &mut App| cx.hide());
    cx.on_action(|_: &HideOthers, cx: &mut App| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx: &mut App| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx: &mut App| front(cx, |window| window.minimize_window()));
    cx.on_action(|_: &Zoom, cx: &mut App| front(cx, |window| window.zoom_window()));
    cx.on_action(|_: &ToggleFullScreen, cx: &mut App| {
        front(cx, |window| window.toggle_fullscreen())
    });
    // The workspace goes with its window, and the running agents with it. What
    // they were saying is on disk and resumable, which is what makes this the
    // same door as ⌘Q rather than a smaller one — and the Dock opens it again.
    cx.on_action(|_: &CloseWindow, cx: &mut App| front(cx, |window| window.remove_window()));

    // These are handled in the workspace window as well. A global handler
    // runs only once every element in the focused path has declined, so these
    // are what answers when the window in front is the settings one.
    cx.on_action(|_: &OpenProject, cx: &mut App| {
        workspace(cx, |this, window, cx| {
            this.open_project_action(&OpenProject, window, cx)
        })
    });
    cx.on_action(|_: &OpenSettings, cx: &mut App| {
        workspace(cx, |this, window, cx| {
            this.open_settings_action(&OpenSettings, window, cx)
        })
    });
    cx.on_action(|_: &WhatsNew, cx: &mut App| {
        workspace(cx, |this, window, cx| {
            this.whats_new_action(&WhatsNew, window, cx)
        })
    });
    cx.on_action(|edit: &EditAgent, cx: &mut App| {
        let edit = edit.clone();
        workspace(cx, move |this, window, cx| {
            this.edit_agent_action(&edit, window, cx)
        })
    });
    cx.on_action(|_: &InstallApp, cx: &mut App| {
        workspace(cx, |this, window, cx| {
            this.install_app_action(&InstallApp, window, cx)
        })
    });
    cx.on_action(|_: &LoadApp, cx: &mut App| {
        workspace(cx, |this, window, cx| {
            this.load_app_action(&LoadApp, window, cx)
        })
    });

    // No chord: looking for a release is not something to reach for by hand
    // twice, and the app does it on its own anyway. Hung on the updater it acts
    // on, so a build that has none also has no handler and no item — see
    // [`menus`].
    if update::supported(cx)
        && let Some(updater) = update::of(cx)
    {
        cx.on_action(move |_: &CheckForUpdates, cx: &mut App| {
            updater.update(cx, |updater, cx| updater.check(true, cx));
        });
    }

    refresh(cx);
}

/// Build the tree again and hand it over, so every item carries the chord the
/// keymap holds *now*, and File names the agents installed *now*.
///
/// Called at launch, after a rebind, after a feature is switched, and after an
/// agent is installed or removed. The rebind is the one that has to be: AppKit keeps the key
/// equivalent it was given and claims the chord before gpui sees it, so a
/// moved shortcut that left the menus alone would leave the old chord firing.
pub fn refresh(cx: &mut App) {
    let menus = menus(cx);
    cx.set_menus(menus);
}

/// The tree.
///
/// No About: an about panel is a window this app does not have, and an item
/// that opens a web page in its place is not one.
fn menus(cx: &App) -> Vec<Menu> {
    // Leads the app menu the way it does in every other mac app. A build that
    // cannot replace itself — a `cargo install` binary, a working copy, an
    // architecture no image is cut for — gets no item rather than one that
    // would decline.
    let mut app = Vec::new();
    if update::supported(cx) {
        app.push(MenuItem::action("Check for Updates…", CheckForUpdates));
        app.push(MenuItem::separator());
    }
    app.extend([
        MenuItem::action("What's New", WhatsNew),
        MenuItem::action("Settings…", OpenSettings),
        MenuItem::separator(),
    ]);
    if NATIVE {
        app.extend([
            MenuItem::action("Hide cydonia", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
        ]);
    }
    app.push(MenuItem::action("Quit cydonia", Quit));
    let file = file_menu(cx);
    vec![
        // Titled for the unbundled binary alone — a bundle takes the first
        // menu's name from `CFBundleName`, which is this same lowercase word.
        Menu::new("cydonia").items(app),
        Menu::new("File").items(file),
        // The text field's actions, which the article's editor does not answer
        // to: it keeps a vocabulary of its own that this crate cannot name. Its
        // ⌘C is its own and reaches it, because macOS leaves a greyed item's
        // key equivalent alone — the item beside it is what goes dim.
        //
        // `os_action` puts them on the responder chain under the names AppKit
        // knows, so cut and paste work in the open panel a project is picked
        // from as well as in our own fields.
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::separator(),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Sidebar", ToggleSidebar),
            MenuItem::action("Toggle Terminal", ToggleTerminal),
            MenuItem::action("Toggle Right Panel", ToggleChanges),
            MenuItem::action("Open Files", crate::view::window::root::OpenFiles),
            MenuItem::action("Open Review", crate::view::window::root::OpenReview),
            MenuItem::separator(),
            // No chord drawn beside either: ⌃⇥ and ⇧⌃⇥ are what step between
            // entries, and gpui has no macOS equivalent for `tab` — an item
            // naming that pair would teach ⌃T. Any other chord put here would
            // be claimed by AppKit ahead of the window, which is what left the
            // pair that used to be drawn here doing nothing at all.
            MenuItem::action("Next Entry", NextEntry),
            MenuItem::action("Previous Entry", PrevEntry),
            MenuItem::separator(),
            MenuItem::action("Back", crate::view::window::root::GoBack),
            MenuItem::action("Forward", crate::view::window::root::GoForward),
            MenuItem::separator(),
            // Here rather than left to the pane's own `···`, because ⌘E is the
            // editor's inline code and only a key equivalent on the bar takes
            // a chord before the focused surface is offered it — see
            // [`crate::view::keymap::Command::PlainText`].
            MenuItem::action("Plain Text", TogglePlainText),
            MenuItem::action("Outline", ToggleOutline),
            MenuItem::action("Find", crate::view::pane::find::FindCard),
            MenuItem::action("Find Next", crate::view::pane::find::FindNext),
            MenuItem::action("Find Previous", crate::view::pane::find::FindPrev),
            MenuItem::action("Search", crate::view::modals::palette::ToggleSearch),
            MenuItem::separator(),
            MenuItem::action("Enter Full Screen", ToggleFullScreen),
        ]),
        // Named exactly this: `setWindowsMenu:` is hung off the title, and it
        // is what appends the window list under whatever we put in it.
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
    ]
}

/// File, whose session items depend on what is installed: one agent is one
/// "New Session", and a second is what brings in the rest. Built before there
/// is a window to read the workspace from.
fn file_menu(cx: &App) -> Vec<MenuItem> {
    let (developer, sessions) = settings::load()
        .map(|settings| (settings.developer_mode, settings.features.sessions))
        .unwrap_or_default();
    let mut file = vec![MenuItem::action("New Session", NewSession)];
    // One row an agent, by name, then one for each open project no agent works
    // in, and the way to make one last: the File menu is where the palette
    // finds them, as a page of their own.
    if sessions {
        let mut identities = cx
            .try_global::<Host>()
            .map(|host| host.runtime.roster().identities)
            .unwrap_or_default();
        identities.sort_by_key(|identity| identity.name.to_lowercase());
        let rows = identities.into_iter().map(|identity| {
            MenuItem::action(
                identity.name,
                NewSessionAs {
                    identity: identity.id,
                },
            )
        });
        let agentless = cx
            .try_global::<Agentless>()
            .map(|agentless| agentless.0.clone());
        let agentless = agentless.into_iter().flatten().map(|(machine, path)| {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            MenuItem::action(
                format!("New Agent in {name}…"),
                EditAgent {
                    machine,
                    id: None,
                    from: None,
                    workspace: Some(path),
                    team: None,
                },
            )
        });
        file.push(MenuItem::submenu(Menu::new(NEW_SESSION_AS).items(
            rows.chain(agentless).chain([MenuItem::action(
                "New Agent…",
                EditAgent {
                    machine: Machine::Local,
                    id: None,
                    from: None,
                    workspace: None,
                    team: None,
                },
            )]),
        )));
        file.push(MenuItem::action("Choose Agent…", ChooseAgent));
    }
    file.extend([
        MenuItem::action("New Tab", crate::view::modals::palette::NewTab),
        MenuItem::separator(),
        MenuItem::action("New Board", NewBoard),
        MenuItem::action("New Article", NewArticle),
        MenuItem::action("New Canvas", NewCanvas),
        MenuItem::action("Import Canvas…", ImportCanvas),
        MenuItem::action("New Design", NewDesign),
        MenuItem::action("New Table", NewTable),
        MenuItem::action("Install App…", InstallApp),
    ]);
    if developer {
        file.push(MenuItem::action("Load App from Folder…", LoadApp));
    }
    file.extend([
        MenuItem::separator(),
        MenuItem::action("Open Project…", OpenProject),
        MenuItem::action("Close Project", CloseProject),
        MenuItem::separator(),
        MenuItem::action("Close Window", CloseWindow),
    ]);
    file
}

/// Run `f` on the window in front. A window command means whichever window
/// that is: ⌘M over settings minimises settings, and ⌘W closes it.
///
/// Left to the next turn, and that is the whole of why it arrives at all: a
/// global handler runs inside the front window's own update, which holds that
/// window out of the app while it runs, so asking for it here and now finds
/// nothing and the command is dropped on the floor. Deferred, it is back.
fn front(cx: &mut App, f: impl FnOnce(&mut Window) + 'static) {
    let Some(window) = cx.active_window() else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, _| f(window));
    });
}

/// Run `f` on the workspace window, brought forward first. Looked up rather
/// than held: ⌘W closes that window and the Dock opens another, so a handle
/// taken at launch outlives the window it names.
fn workspace(cx: &mut App, f: impl FnOnce(&mut Cydonia, &mut Window, &mut Context<Cydonia>)) {
    let Some(handle) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<Cydonia>())
    else {
        return;
    };
    let _ = handle.update(cx, |this, window, cx| {
        window.activate_window();
        f(this, window, cx);
    });
}

impl Cydonia {
    /// Hang the menu's commands on the root, each under the condition that
    /// makes it mean something — a board cannot be started in a window with no
    /// project open, so with none there is nothing here to handle `NewBoard`
    /// and macOS greys the item.
    ///
    /// The window's own editing actions are not here: they are bound inside a
    /// key context, no menu names them, and they are wanted for as long as the
    /// field they belong to is up.
    pub(crate) fn commands(&self, root: Div, cx: &mut Context<Self>) -> Div {
        let workspace = self.workspace.read(cx);
        let features = &workspace.settings.features;
        let (sessions, boards, tables) = (features.sessions, features.boards, features.tables);
        let (canvases, designs) = (features.canvases, features.designs);
        let developer = workspace.settings.developer_mode;
        let (review, files) = (features.panel.review, features.panel.files);
        let project = workspace.active.is_some();
        // Nothing on screen is nothing to step from — the launch view is not
        // an entry, and its neighbour is not another one.
        let showing = self.showing(cx);
        let entries = showing.is_some();

        root.on_action(cx.listener(Self::toggle_sidebar_action))
            .on_action(cx.listener(Self::toggle_search))
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::open_project_action))
            .on_action(cx.listener(Self::open_settings_action))
            .on_action(cx.listener(Self::install_app_action))
            .on_action(cx.listener(Self::whats_new_action))
            .when(sessions, |root| {
                root.on_action(cx.listener(Self::edit_agent_action))
                    .on_action(cx.listener(Self::new_session_as_action))
            })
            .when(developer, |root| {
                root.on_action(cx.listener(Self::load_app_action))
            })
            .when(project, |root| {
                root.on_action(cx.listener(Self::close_project_action))
                    .on_action(cx.listener(Self::new_article_action))
                    .when(canvases, |root| {
                        root.on_action(cx.listener(Self::new_canvas_action))
                            .on_action(cx.listener(Self::import_canvas_action))
                    })
                    .when(designs, |root| {
                        root.on_action(cx.listener(Self::new_design_action))
                    })
                    .when(sessions, |root| {
                        root.on_action(cx.listener(Self::new_session_action))
                            .on_action(cx.listener(Self::choose_agent_action))
                    })
                    .when(boards, |root| {
                        root.on_action(cx.listener(Self::new_board_action))
                    })
                    .when(tables, |root| {
                        root.on_action(cx.listener(Self::new_table_action))
                    })
            })
            // The bottom panel is the window's, not a pane's: it stands under
            // whatever is showing, a space included. A project is what it
            // needs, for the directory its first shell opens in.
            .when(project, |root| {
                root.on_action(cx.listener(Self::toggle_terminal))
            })
            .when(review, |root| {
                root.on_action(cx.listener(
                    |this, _: &crate::view::window::root::OpenReview, window, cx| {
                        this.show_changes(window, cx)
                    },
                ))
            })
            .when(files, |root| {
                root.on_action(cx.listener(
                    |this, _: &crate::view::window::root::OpenFiles, window, cx| {
                        this.toggle_files(window, cx)
                    },
                ))
            })
            // Pane-specific commands grey themselves everywhere else.
            .when(showing == Some(Kind::Article), |root| {
                root.on_action(cx.listener(Self::toggle_plain_text))
                    .on_action(cx.listener(Self::toggle_outline))
            })
            .when(
                matches!(showing, Some(Kind::Board | Kind::Article | Kind::Session)),
                |root| root.on_action(cx.listener(Self::find_card)),
            )
            .when(
                matches!(showing, Some(Kind::Article | Kind::Session)),
                |root| {
                    root.on_action(cx.listener(Self::find_next))
                        .on_action(cx.listener(Self::find_prev))
                },
            )
            .when(entries, |root| {
                root.on_action(cx.listener(Self::next_entry))
                    .on_action(cx.listener(Self::prev_entry))
            })
            // Only with somewhere to go, so the menu greys out the other.
            .when(self.history.can_go_back(), |root| {
                root.on_action(cx.listener(Self::go_back))
            })
            .when(self.history.can_go_forward(), |root| {
                root.on_action(cx.listener(Self::go_forward))
            })
    }
}

/// One menu of the tree as a row that opens it. Each item dispatches its action
/// to the window, greyed where nothing in the focused path would handle it.
/// One item of the tree, flattened for the search palette.
pub(crate) struct Command {
    pub name: gpui::SharedString,
    /// The menu it sits in, outermost first.
    pub menu: gpui::SharedString,
    pub run: Run,
    pub shortcut: Option<gpui::SharedString>,
    /// The keys of its first chord, when it is bound to a single chord, as
    /// [`chord_keys`] names them.
    pub keys: Option<Vec<String>>,
}

/// What picking a [`Command`] does.
pub(crate) enum Run {
    Action(Box<dyn gpui::Action>),
    /// A submenu: the commands it holds that can run.
    Page(Vec<Command>),
}

impl Clone for Command {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            menu: self.menu.clone(),
            run: match &self.run {
                Run::Action(action) => Run::Action(action.boxed_clone()),
                Run::Page(commands) => Run::Page(commands.clone()),
            },
            shortcut: self.shortcut.clone(),
            keys: self.keys.clone(),
        }
    }
}

impl Command {
    /// What names it across launches: its menu path and its name.
    pub fn key(&self) -> String {
        format!("{} › {}", self.menu, self.name)
    }
}

/// Every item of the tree the focused surface can run, in menu order. A
/// submenu inside a menu is one command, holding what it can run.
pub(crate) fn commands(window: &Window, cx: &App) -> Vec<Command> {
    fn walk(menu: OwnedMenu, path: &str, window: &Window, cx: &App, out: &mut Vec<Command>) {
        let path = match path {
            "" => menu.name.to_string(),
            _ => format!("{path} › {}", menu.name),
        };
        for item in menu.items {
            match item {
                OwnedMenuItem::Submenu(menu) => {
                    let name = menu.name.clone();
                    let mut held = Vec::new();
                    walk(menu, &path, window, cx, &mut held);
                    if !held.is_empty() {
                        out.push(Command {
                            name,
                            menu: path.clone().into(),
                            run: Run::Page(held),
                            shortcut: None,
                            keys: None,
                        });
                    }
                }
                OwnedMenuItem::Action { name, action, .. } => {
                    if !window.is_action_available(&*action, cx) {
                        continue;
                    }
                    let binding = window.highest_precedence_binding_for_action(&*action);
                    let keys = binding
                        .as_ref()
                        .filter(|binding| binding.keystrokes().len() == 1)
                        .map(|binding| {
                            let stroke = &binding.keystrokes()[0];
                            chord_keys(stroke.modifiers(), stroke.key())
                        });
                    out.push(Command {
                        name: name.into(),
                        menu: path.clone().into(),
                        shortcut: bezel::ui::keys::shortcut(&*action, window, cx),
                        run: Run::Action(action),
                        keys,
                    });
                }
                OwnedMenuItem::Separator | OwnedMenuItem::SystemMenu(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    for menu in cx.get_menus().unwrap_or_default() {
        walk(menu, "", window, cx, &mut out);
    }
    out
}

/// A chord as a sorted set of lowercase key names: `ctrl`, `alt`, `shift`,
/// `cmd` for the platform key, `fn`, and the key itself.
pub(crate) fn chord_keys(modifiers: &gpui::Modifiers, key: &str) -> Vec<String> {
    let mut keys: Vec<String> = [
        (modifiers.control, "ctrl"),
        (modifiers.alt, "alt"),
        (modifiers.shift, "shift"),
        (modifiers.platform, "cmd"),
        (modifiers.function, "fn"),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .map(|(_, name)| name.to_owned())
    .chain(std::iter::once(key.to_lowercase()))
    .collect();
    keys.sort();
    keys
}

/// A query read as a chord, in [`chord_keys`]'s names, if it names at least a
/// modifier and a key: `ctrl+shift+f`, `Ctrl Shift F`, `⌘⇧F`.
pub(crate) fn query_keys(query: &str) -> Option<Vec<String>> {
    let mut spaced = String::new();
    for ch in query.chars() {
        match ch {
            '⌘' | '⌃' | '⌥' | '⇧' => {
                spaced.push(' ');
                spaced.push(ch);
                spaced.push(' ');
            }
            '+' | '-' => spaced.push(' '),
            _ => spaced.push(ch),
        }
    }
    let mut keys: Vec<String> = spaced
        .split_whitespace()
        .map(|token| {
            match token.to_lowercase().as_str() {
                "⌃" | "control" => "ctrl",
                "⌥" | "option" | "opt" => "alt",
                "⇧" => "shift",
                "⌘" | "command" | "super" | "meta" | "win" => "cmd",
                "esc" => "escape",
                "return" => "enter",
                other => return other.to_owned(),
            }
            .to_owned()
        })
        .collect();
    let modifier = |key: &String| matches!(key.as_str(), "ctrl" | "alt" | "shift" | "cmd" | "fn");
    if keys.len() < 2 || !keys.iter().any(modifier) || keys.iter().all(modifier) {
        return None;
    }
    keys.sort();
    keys.dedup();
    Some(keys)
}
