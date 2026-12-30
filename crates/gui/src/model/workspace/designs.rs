//! The designs a project holds, and their artboards. Every write is a
//! `protocol::designs` call on the runtime; the designs change on the events
//! it makes.

use crate::model::{
    host::Answered as _,
    project::{HeldDesign, Machine},
    workspace::{Entry, Member, Showing, Workspace, references::Resolved},
};
use artifact::{
    design::{Artboard, Cell, Design},
    kind::Kind,
    reference::{self, Reference, Target, Within},
    web::Viewport,
};
use bezel::gpui::{Context, Entity, Task};
use protocol::{design::Event, designs};
use std::{collections::HashMap, path::PathBuf};

/// Why a call on a design that is not open answers nothing.
const GONE: &str = "This design no longer exists";

impl Workspace {
    pub fn new_design(
        &mut self,
        project: usize,
        cx: &mut Context<Self>,
    ) -> Task<Result<Member, String>> {
        if !self.settings.features.designs {
            return Task::ready(Err("Designs are switched off.".into()));
        }
        let Some(open) = self.projects.get(project) else {
            return Task::ready(Err("project is no longer open".into()));
        };
        let (id, machine, create) = (
            open.id,
            open.machine,
            designs::Request::create {
                project: open.path.clone(),
                title: String::new(),
            },
        );
        self.call(machine, create, cx)
            .answered(self, cx, move |_, made, _| match made {
                designs::Response::create(made) => Ok(Member::new(id, Kind::Design, made?.id)),
                _ => Err("the design was not made".into()),
            })
    }

    pub fn design_entities(&self) -> Vec<Entity<Design>> {
        self.projects
            .iter()
            .flat_map(|project| &project.designs)
            .map(|held| held.design.clone())
            .collect()
    }

    pub fn design_entity(&self, entry: &Entry) -> Option<&Entity<Design>> {
        let project = self.project(entry.project)?;
        Some(&project.designs.get(project.design_ix(&entry.id)?)?.design)
    }

    /// The designs and films in front in a pane, whose pages' revisions a
    /// reload reads.
    pub(super) fn shown_pages(&self) -> Vec<Entry> {
        self.arranged()
            .map(|space| space.tree.fronts())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|member| {
                member
                    .entry()
                    .filter(|entry| matches!(entry.kind, Kind::Design | Kind::Film))
                    .cloned()
            })
            .collect()
    }

    /// Apply a `designs` event to the project it is about.
    pub(super) fn apply_design(&mut self, machine: Machine, event: Event, cx: &mut Context<Self>) {
        let path = match &event {
            Event::Listed(shelf) => &shelf.project,
            Event::Changed { project, .. }
            | Event::Read { project, .. }
            | Event::Removed { project, .. } => project,
        };
        let id = self.ids.intern(machine, path);
        let Some(ix) = self.project_ix(id) else {
            return;
        };
        let archived = |design: &Entity<Design>, fresh: &Design, cx: &Context<Self>| {
            design.read(cx).archived != fresh.archived
        };
        let open = &mut self.projects[ix];
        let mut prune = false;
        match event {
            Event::Listed(shelf) => {
                let selected = open
                    .design
                    .and_then(|ix| open.designs.get(ix))
                    .map(|held| held.id.clone());
                let mut held: HashMap<String, HeldDesign> = open
                    .designs
                    .drain(..)
                    .map(|held| (held.id.clone(), held))
                    .collect();
                open.designs = shelf
                    .designs
                    .into_iter()
                    .map(|fresh| {
                        let fresh = Design::from(fresh);
                        match held.remove(&fresh.id) {
                            Some(kept) => {
                                kept.design.update(cx, |held, cx| {
                                    if *held != fresh {
                                        *held = fresh;
                                        cx.notify();
                                    }
                                });
                                kept
                            }
                            None => HeldDesign::new(fresh, cx),
                        }
                    })
                    .collect();
                open.design = selected.and_then(|id| open.design_ix(&id));
                cx.notify();
            }
            Event::Changed { design, .. } | Event::Read { design, .. } => {
                let fresh = Design::from(design);
                match open.design_ix(&fresh.id) {
                    Some(at) => {
                        let held = &open.designs[at].design;
                        prune = archived(held, &fresh, cx);
                        held.update(cx, |held, cx| {
                            if *held != fresh {
                                *held = fresh;
                                cx.notify();
                            }
                        });
                    }
                    None => {
                        open.designs.insert(0, HeldDesign::new(fresh, cx));
                        open.design = open.design.map(|at| at + 1);
                    }
                }
                cx.notify();
            }
            Event::Removed { design, .. } => {
                let Some(at) = open.design_ix(&design) else {
                    return;
                };
                open.designs.remove(at);
                open.design = open
                    .design
                    .filter(|open| *open != at)
                    .map(|open| if open > at { open - 1 } else { open });
                cx.notify();
            }
        }
        if prune {
            self.prune_archived(cx);
        }
    }

    /// Make `designs` call `request` on the machine, made of the path of the
    /// project of the design `entry` names and its id, then apply the events
    /// it made. `None` where its project is not open.
    fn call_designs(
        &mut self,
        entry: &Entry,
        cx: &mut Context<Self>,
        request: impl FnOnce(PathBuf, String) -> designs::Request,
    ) -> Option<Task<designs::Response>> {
        let open = self.project(entry.project)?;
        let (machine, path) = (open.machine, open.path.clone());
        Some(self.call(machine, request(path, entry.id.clone()), cx))
    }

    /// Read the revisions of the design's artboards, where they are not yet.
    pub fn load_design(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let Some(held) = self.design_entity(entry) else {
            return;
        };
        if held.read(cx).revisions_loaded {
            return;
        }
        if let Some(loaded) = self.call_designs(entry, cx, |project, design| {
            designs::Request::load_revisions { project, design }
        }) {
            loaded.detach();
        }
    }

    pub fn rename_design(&mut self, entry: &Entry, title: String, cx: &mut Context<Self>) {
        if let Some(renamed) =
            self.call_designs(entry, cx, |project, design| designs::Request::rename {
                project,
                design,
                title,
            })
        {
            renamed.detach();
        }
    }

    pub fn archive_design(
        &mut self,
        entry: &Entry,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(archive) =
            self.call_designs(entry, cx, |project, design| designs::Request::archive {
                project,
                design,
                archived,
            })
        else {
            return Task::ready(false);
        };
        archive.answered(self, cx, |_, archived, _| {
            matches!(archived, designs::Response::archive(true))
        })
    }

    pub fn set_design_viewport(
        &mut self,
        entry: &Entry,
        viewport: Viewport,
        cx: &mut Context<Self>,
    ) {
        if let Some(set) = self.call_designs(entry, cx, |project, design| {
            designs::Request::set_viewport {
                project,
                design,
                viewport,
            }
        }) {
            set.detach();
        }
    }

    /// Put each artboard named at its cell, in order.
    pub fn place_artboards(
        &mut self,
        entry: &Entry,
        cells: Vec<(String, Cell)>,
        cx: &mut Context<Self>,
    ) {
        if let Some(placed) =
            self.call_designs(entry, cx, |project, design| designs::Request::place {
                project,
                design,
                cells,
            })
        {
            placed.detach();
        }
    }

    pub fn add_design_artboard(
        &mut self,
        entry: &Entry,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<Artboard, String>> {
        let title = title.to_owned();
        let Some(added) = self.call_designs(entry, cx, |project, design| {
            designs::Request::add_artboard {
                project,
                design,
                title,
                cell: None,
            }
        }) else {
            return Task::ready(Err(GONE.into()));
        };
        added.answered(self, cx, |_, added, _| match added {
            designs::Response::add_artboard(added) => added,
            _ => Err(GONE.into()),
        })
    }

    /// Copy the artboard `link` names into the design `entry` names, at
    /// `cell`. The two designs are on one machine.
    pub fn copy_artboard(
        &mut self,
        entry: &Entry,
        link: &str,
        cell: Option<Cell>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Artboard, String>> {
        let Some(Reference {
            project: name,
            target:
                Target::Entry {
                    number,
                    within:
                        Some(Within::Sheet {
                            id: Some(artboard),
                            range: None,
                        }),
                },
        }) = reference::parse(link)
        else {
            return Task::ready(Err(format!("{link} names no artboard")));
        };
        let named = Reference::entry(name, number, None).to_string();
        let (from, from_design) = match self.resolve_entry(&named, cx) {
            Ok(Resolved {
                project,
                showing: Showing::Design(id),
                ..
            }) => (project, id),
            Ok(_) => return Task::ready(Err(format!("{named} is not a design"))),
            Err(error) => return Task::ready(Err(error)),
        };
        let (Some(source), Some(target)) = (self.project(from), self.project(entry.project)) else {
            return Task::ready(Err(GONE.into()));
        };
        if source.machine != target.machine {
            return Task::ready(Err(
                "An artboard is copied only between designs on the same machine".into(),
            ));
        }
        let from = source.path.clone();
        let Some(copied) = self.call_designs(entry, cx, |project, design| {
            designs::Request::copy_artboard {
                from,
                from_design,
                artboard: artboard.to_string(),
                project,
                design,
                cell,
            }
        }) else {
            return Task::ready(Err(GONE.into()));
        };
        copied.answered(self, cx, |_, copied, _| match copied {
            designs::Response::copy_artboard(copied) => copied,
            _ => Err(GONE.into()),
        })
    }

    pub fn rename_artboard(
        &mut self,
        entry: &Entry,
        artboard: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let (artboard, title) = (artboard.to_owned(), title.to_owned());
        let Some(renamed) = self.call_designs(entry, cx, |project, design| {
            designs::Request::rename_artboard {
                project,
                design,
                artboard,
                title,
            }
        }) else {
            return Task::ready(Err(GONE.into()));
        };
        renamed.answered(self, cx, |_, renamed, _| match renamed {
            designs::Response::rename_artboard(renamed) => renamed,
            _ => Err(GONE.into()),
        })
    }

    /// Give artboard `artboard` exactly `note`; answers whether it is there
    /// to take one.
    pub fn set_artboard_note(
        &mut self,
        entry: &Entry,
        artboard: String,
        note: String,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(set) =
            self.call_designs(entry, cx, |project, design| designs::Request::set_note {
                project,
                design,
                artboard,
                note,
            })
        else {
            return Task::ready(false);
        };
        set.answered(self, cx, |_, set, _| {
            matches!(set, designs::Response::set_note(true))
        })
    }

    pub fn remove_design_artboard(
        &mut self,
        entry: &Entry,
        artboard: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let artboard = artboard.to_owned();
        let Some(removed) = self.call_designs(entry, cx, |project, design| {
            designs::Request::remove_artboard {
                project,
                design,
                artboard,
            }
        }) else {
            return Task::ready(Err(GONE.into()));
        };
        removed.answered(self, cx, |_, removed, _| match removed {
            designs::Response::remove_artboard(removed) => removed,
            _ => Err(GONE.into()),
        })
    }

    pub fn delete_design(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some((machine, path, id)) = self.projects.get(project).and_then(|open| {
            Some((
                open.machine,
                open.path.clone(),
                open.designs.get(ix)?.id.clone(),
            ))
        }) else {
            return;
        };
        let remove = designs::Request::remove {
            project: path,
            design: id,
        };
        self.call(machine, remove, cx).detach();
    }
}
