//! Project-root file navigation, read by the runtime.

use crate::model::{host::Host, project::Machine};
use bezel::{
    gpui::{
        self, Context, Entity, EventEmitter, Focusable, Render, Subscription, Task,
        UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
    },
    theme::{TextStyle, Theme, Typeset},
    ui::{
        icons,
        input::{FieldEvent, TextField},
    },
};
use protocol::{
    file::{Entry, Event},
    files,
};
use std::{collections::HashSet, path::PathBuf};

gpui::actions!(file_tree, [ToggleFilter]);

pub struct Open(pub PathBuf);

pub struct Files {
    /// The machine `root` is on, whose `files` service reads the tree.
    machine: Machine,
    root: PathBuf,
    focus: gpui::FocusHandle,
    filter_open: bool,
    filter: Entity<TextField>,
    expanded: HashSet<PathBuf>,
    entries: Vec<Entry>,
    pub selected: Option<PathBuf>,
    error: Option<String>,
    loading: bool,
    truncated: bool,
    scroll: UniformListScrollHandle,
    _filter: Subscription,
    load: Option<Task<()>>,
}
impl EventEmitter<Open> for Files {}

impl Files {
    pub fn new(machine: Machine, root: PathBuf, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| TextField::new(cx).with_placeholder("Filter files…"));
        let watch = cx.subscribe(&filter, |this, _, event: &FieldEvent, cx| {
            if matches!(event, FieldEvent::Changed(_)) {
                this.refresh(cx);
            }
        });
        let mut this = Self {
            machine,
            root,
            focus: cx.focus_handle(),
            filter_open: false,
            filter,
            expanded: HashSet::new(),
            entries: Vec::new(),
            selected: None,
            error: None,
            loading: false,
            truncated: false,
            scroll: UniformListScrollHandle::new(),
            _filter: watch,
            load: None,
        };
        this.refresh(cx);
        this
    }

    pub fn toggle_filter(&mut self, _: &ToggleFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_open = !self.filter_open;
        if self.filter_open {
            window.focus(&self.filter.focus_handle(cx), cx);
        } else {
            self.filter
                .update(cx, |filter, cx| filter.set_content("", cx));
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Read the tree again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let expanded = self.expanded.iter().cloned().collect();
        let query = self.filter.read(cx).content().to_string();
        self.loading = true;
        let tree = Host::ask(cx, self.machine, move |ticket| files::Request::tree {
            root,
            expanded,
            query,
            ticket,
        });
        self.load = Some(cx.spawn(async move |this, cx| {
            let Ok(Event::Tree { tree, .. }) = tree.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                let mut changed = this.entries.is_empty();
                match tree {
                    Ok(tree) => {
                        let (entries, truncated) = (tree.entries, tree.truncated);
                        changed |= this.entries != entries
                            || this.truncated != truncated
                            || this.error.is_some();
                        this.entries = entries;
                        this.truncated = truncated;
                        this.error = None;
                    }
                    Err(error) => {
                        changed |= this.error.as_ref() != Some(&error);
                        this.error = Some(error);
                    }
                }
                if changed {
                    cx.notify();
                }
            });
        }));
        // "Loading files…" stands in for a tree with nothing in it yet.
        if self.entries.is_empty() {
            cx.notify();
        }
    }

    pub fn reveal(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.selected == path {
            return;
        }
        if let Some(path) = &path {
            let mut parent = path.parent();
            while let Some(dir) = parent {
                if dir == self.root || !dir.starts_with(&self.root) {
                    break;
                }
                self.expanded.insert(dir.to_path_buf());
                parent = dir.parent();
            }
        }
        self.selected = path;
        self.refresh(cx);
        cx.notify();
    }
}
impl Focusable for Files {
    fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        if self.filter_open {
            self.filter.focus_handle(cx)
        } else {
            self.focus.clone()
        }
    }
}
impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let searching = !self.filter.read(cx).content().is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(8.))
            .gap(px(6.))
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::toggle_filter))
            .when(self.filter_open, |tree| tree.child(self.filter.clone()))
            .when_some(self.error.clone(), |tree, error| {
                tree.child(div().text_style(TextStyle::Caption).child(error))
            })
            .when(self.truncated, |tree| {
                tree.child(
                    div()
                        .text_style(TextStyle::Caption)
                        .child("Showing the first 20,000 entries."),
                )
            })
            .when(self.entries.is_empty(), |tree| {
                tree.child(
                    div()
                        .p(px(8.))
                        .text_color(theme.text_muted)
                        .child(if self.loading {
                            "Loading files…"
                        } else {
                            "No files found"
                        }),
                )
            })
            .child(
                uniform_list(
                    "project-files",
                    self.entries.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|index| {
                                let entry = this.entries[index].clone();
                                let label = if searching {
                                    entry
                                        .path
                                        .strip_prefix(&this.root)
                                        .unwrap_or(&entry.path)
                                        .display()
                                        .to_string()
                                } else {
                                    entry
                                        .path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into_owned()
                                };
                                let icon = if entry.directory {
                                    if this.expanded.contains(&entry.path) {
                                        icons::files::FolderOpen
                                    } else {
                                        icons::files::Folder
                                    }
                                } else {
                                    icons::files::File
                                };
                                let selected = this.selected.as_ref() == Some(&entry.path);
                                div()
                                    .id(("project-file", index))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .pl(px(6. + entry.depth as f32 * 12.))
                                    .pr(px(6.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .text_style(TextStyle::Body)
                                    .when(selected, |row| row.bg(theme.element_hover))
                                    .hover(|row| row.bg(theme.element_hover))
                                    .child(
                                        icons::icon(icon)
                                            .size(px(14.))
                                            .flex_none()
                                            .text_color(theme.text_muted),
                                    )
                                    .child(div().min_w_0().truncate().child(label))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if entry.directory {
                                            if !this.expanded.remove(&entry.path) {
                                                this.expanded.insert(entry.path.clone());
                                            }
                                            this.filter.update(cx, |filter, cx| {
                                                if !filter.content().is_empty() {
                                                    filter.set_content("", cx);
                                                }
                                            });
                                            this.refresh(cx);
                                            cx.notify();
                                        } else {
                                            cx.emit(Open(entry.path.clone()));
                                        }
                                    }))
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .track_scroll(&self.scroll),
            )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/files.rs"]
mod tests;
