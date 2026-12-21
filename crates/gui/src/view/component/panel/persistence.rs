//! Window-independent right-panel tabs and unsaved file buffers.

use super::*;
use artifact::kind::Kind;
use bezel::gpui::App;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How long a drag stands still before its width is written down. A resize is
/// a burst of moves, and the file is rewritten whole each time.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(400);

#[derive(Clone, Serialize, Deserialize)]
enum SavedTab {
    Review,
    Terminal(PathBuf),
    File {
        path: PathBuf,
        draft: Option<(String, String)>,
    },
    Browser {
        id: u64,
        url: String,
        title: String,
    },
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct SavedPanel {
    /// Whether the panel was up in this session when the app last wrote. Read
    /// back by [`Cydonia::sync_changes`], which is the only thing that opens a
    /// panel nobody pressed for.
    pub(super) open: bool,
    tabs: Vec<SavedTab>,
    active: Option<usize>,
    files_open: bool,
    files_width: f32,
}

#[cfg(any(not(target_os = "linux"), test))]
impl SavedPanel {
    pub(super) fn remove_browsers(&mut self) {
        let active = self.active;
        let mut kept = 0;
        let mut selected = None;
        for (index, tab) in self.tabs.iter().enumerate() {
            if !matches!(tab, SavedTab::Browser { .. }) {
                if Some(index) == active {
                    selected = Some(kept);
                }
                kept += 1;
            }
        }
        self.tabs
            .retain(|tab| !matches!(tab, SavedTab::Browser { .. }));
        self.active = selected.or_else(|| (!self.tabs.is_empty()).then_some(0));
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn remove_saved_browsers() -> std::io::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };
    if !path.exists() {
        return Ok(());
    }
    let mut saved: SavedPanels = serde_json::from_slice(&std::fs::read(&path)?)?;
    for panel in saved.projects.values_mut() {
        panel.remove_browsers();
    }
    artifact::fs::save(&path, serde_json::to_vec(&saved)?)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedPanels {
    /// The share of the row the right-hand panel was dragged to. Absent until
    /// the split is dragged. An older file holds a `width` in pixels instead,
    /// which is not read.
    #[serde(skip_serializing_if = "Option::is_none")]
    share: Option<f32>,
    /// Absent until the bottom panel is dragged.
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal_height: Option<f32>,
    /// One panel per working directory on this machine — see
    /// [`Cydonia::changes_for`].
    projects: BTreeMap<PathBuf, SavedPanel>,
}

fn path() -> Option<PathBuf> {
    runtime::config::dir()
        .ok()
        .map(|dir| dir.join("right-panels.json"))
}

fn load() -> SavedPanels {
    path()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl Panel {
    fn snapshot(&self, open: bool, cx: &App) -> SavedPanel {
        if let Some(saved) = &self.restore_pending {
            return SavedPanel {
                open,
                ..saved.clone()
            };
        }
        // A saved machine's terminals end with its connection.
        let kept: Vec<(usize, &Tab)> = self
            .ordered()
            .filter(|(_, tab)| {
                !(matches!(tab.content, Content::Terminal(_))
                    && matches!(self.machine, Machine::Saved(_)))
            })
            .collect();
        SavedPanel {
            open,
            active: self
                .strip
                .active()
                .and_then(|active| kept.iter().position(|(id, _)| id == active)),
            tabs: kept
                .into_iter()
                .map(|(_, tab)| match &tab.content {
                    Content::Review(_) => SavedTab::Review,
                    Content::Terminal(terminal) => {
                        SavedTab::Terminal(terminal.read(cx).directory.clone())
                    }
                    #[cfg(not(target_os = "linux"))]
                    Content::Browser(browser) => {
                        let browser = browser.read(cx);
                        SavedTab::Browser {
                            id: browser.id,
                            url: browser.url().to_owned(),
                            title: browser.title.clone(),
                        }
                    }
                    Content::File(file) => {
                        let file = file.read(cx);
                        SavedTab::File {
                            path: file.path.clone(),
                            draft: file.draft_snapshot(cx),
                        }
                    }
                })
                .collect(),
            files_open: self.files_open,
            files_width: self.files_width,
        }
    }

    pub(crate) fn restore_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = self.restore_pending.take() else {
            return;
        };
        let focus = window.focused(cx);
        let cwd = self.cwd.clone();
        let mut active = None;
        for (index, tab) in saved.tabs.into_iter().enumerate() {
            match tab {
                SavedTab::Review => self.review(cx),
                SavedTab::Terminal(directory) => {
                    self.cwd = if directory.is_dir() {
                        directory
                    } else {
                        cwd.clone()
                    };
                    self.terminal(window, cx);
                }
                #[cfg(not(target_os = "linux"))]
                SavedTab::Browser { id, url, title } => {
                    if self.tabs.browser {
                        self.browser(id, url, title, cx);
                    }
                }
                #[cfg(target_os = "linux")]
                SavedTab::Browser { .. } => {}
                SavedTab::File { path, draft } => {
                    self.open_file(path, cx);
                    if let Some(draft) = draft
                        && let Some(Content::File(file)) = self.front().map(|tab| &tab.content)
                    {
                        file.update(cx, |file, cx| file.restore_draft(draft, cx));
                    }
                }
            }
            if saved.active == Some(index) {
                active = self.strip.active().copied();
            }
        }
        self.cwd = cwd;
        if let Some(id) = active {
            self.strip.activate(&id);
        }
        self.files_width = if saved.files_width.is_finite() {
            saved.files_width.clamp(140., 600.)
        } else {
            220.
        };
        if saved.files_open {
            self.files(window, cx);
        }
        self.focus_pending = false;
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
    }
}

impl Cydonia {
    /// Write the layout once the drag it came from has settled.
    ///
    /// Quitting is not a save point that can be relied on: ⌘Q, a crash and a
    /// killed `cargo run` all end the process without running a hook.
    pub(crate) fn save_panel_layout_settled(&mut self, cx: &mut Context<Self>) {
        self.panel_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| {
                this.panel_save = None;
                this.save_panel_layout(cx);
            })
            .ok();
        }));
    }

    pub(crate) fn restore_panel_layout(&mut self) {
        let saved = load();
        self.changes_share = saved
            .share
            .filter(|share| share.is_finite() && *share > 0. && *share < 1.);
        self.terminal_height = saved
            .terminal_height
            .filter(|height| height.is_finite() && *height >= 120.);
    }

    pub(crate) fn save_panel_layout(&mut self, cx: &mut App) {
        let mut saved = load();
        saved.share = self.changes_share;
        saved.terminal_height = self.terminal_height;
        // The session in front is kept on disk and remembered as its
        // project's last entry here, which is the one write that still happens
        // per session rather than per directory.
        if self.showing(cx) == Some(Kind::Session)
            && let Some(id) = self.workspace.read(cx).active_id()
        {
            self.workspace
                .update(cx, |workspace, cx| workspace.retain_active_session(id, cx));
        }
        // What the directory in front is at has not been written back to the
        // map yet — `follow_changes` only does that on the way out of one.
        for (place, panel) in &self.right_panels {
            let (Machine::Local, cwd) = place else {
                continue;
            };
            let open = match self.changes_for.as_ref() == Some(place) {
                true => self.changes_open,
                false => self.changes_shown.get(place).copied().unwrap_or(false),
            };
            saved
                .projects
                .insert(cwd.clone(), panel.read(cx).snapshot(open, cx));
        }
        let Some(path) = path() else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec(&saved) {
            let _ = artifact::fs::save(&path, bytes);
        }
    }
}

/// What was saved of the panel for directory `place`. Only this machine's
/// panels are saved.
pub(super) fn saved_panel(place: &(Machine, PathBuf)) -> Option<SavedPanel> {
    let (Machine::Local, cwd) = place else {
        return None;
    };
    load().projects.get(cwd).cloned()
}

#[cfg(test)]
#[path = "../../../../tests/unit/browser_data.rs"]
mod browser_data_tests;
