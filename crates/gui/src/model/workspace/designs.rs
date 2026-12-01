//! The designs a project holds, and their artboards. Every write is a
//! `protocol::designs` call on the runtime; the designs change on the events
//! it makes.

use crate::model::{
    project::HeldDesign,
    workspace::{Entry, Member, Workspace},
};
use artifact::{
    design::{Artboard, Cell, Design},
    kind::Kind,
    web::Viewport,
};
use bezel::gpui::{Context, Entity};
use protocol::{design::Event, designs::Handler as _};
use runtime::designs::Designs;
use std::{collections::HashMap, path::PathBuf};

impl Workspace {
    pub fn new_design(&mut self, project: usize, cx: &mut Context<Self>) -> Result<Member, String> {
        if !self.settings.features.designs {
            return Err("Designs are switched off.".into());
        }
        let path = self
            .projects
            .get(project)
            .map(|open| open.path.clone())
            .ok_or("project is no longer open")?;
        let made =
            self.run_projects(cx, |runtime| runtime.designs().create(path, String::new()))?;
        Ok(Member::new(
            self.projects[project].id,
            Kind::Design,
            made.id,
        ))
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

    pub(super) fn shown_designs(&self) -> Vec<Entry> {
        self.arranged()
            .map(|space| space.tree.fronts())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|member| {
                member
                    .entry()
                    .filter(|entry| entry.kind == Kind::Design)
                    .cloned()
            })
            .collect()
    }

    /// Apply a `designs` event to the project it is about.
    pub(super) fn apply_design(&mut self, event: Event, cx: &mut Context<Self>) {
        let path = match &event {
            Event::Listed(shelf) => &shelf.project,
            Event::Changed { project, .. }
            | Event::Read { project, .. }
            | Event::Removed { project, .. } => project,
        };
        let id = self.ids.intern(path);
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

    /// Make a `designs` call on the runtime about the design `entry` names,
    /// then apply the events it made. `None` where its project is not open.
    fn run_designs<T>(
        &mut self,
        entry: &Entry,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Designs, PathBuf, String) -> T,
    ) -> Option<T> {
        let path = self.project(entry.project)?.path.clone();
        let id = entry.id.clone();
        Some(self.run_projects(cx, |runtime| f(&mut runtime.designs(), path, id)))
    }

    /// Read the revisions of the design's artboards, where they are not yet.
    pub fn load_design(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let Some(held) = self.design_entity(entry) else {
            return;
        };
        if held.read(cx).revisions_loaded {
            return;
        }
        self.run_designs(entry, cx, |designs, path, id| {
            designs.load_revisions(path, id)
        });
    }

    pub fn rename_design(&mut self, entry: &Entry, title: String, cx: &mut Context<Self>) {
        self.run_designs(entry, cx, |designs, path, id| {
            designs.rename(path, id, title)
        });
    }

    pub fn archive_design(
        &mut self,
        entry: &Entry,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.run_designs(entry, cx, |designs, path, id| {
            designs.archive(path, id, archived)
        })
        .unwrap_or(false)
    }

    pub fn set_design_viewport(
        &mut self,
        entry: &Entry,
        viewport: Viewport,
        cx: &mut Context<Self>,
    ) {
        self.run_designs(entry, cx, |designs, path, id| {
            designs.set_viewport(path, id, viewport)
        });
    }

    /// Put each artboard named at its cell, in order.
    pub fn place_artboards(
        &mut self,
        entry: &Entry,
        cells: Vec<(String, Cell)>,
        cx: &mut Context<Self>,
    ) {
        self.run_designs(entry, cx, |designs, path, id| {
            designs.place(path, id, cells)
        });
    }

    pub fn add_design_artboard(
        &mut self,
        entry: &Entry,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Result<Artboard, String> {
        let title = title.to_owned();
        self.run_designs(entry, cx, |designs, path, id| {
            designs.add_artboard(path, id, title, None)
        })
        .unwrap_or_else(|| Err("This design no longer exists".into()))
    }

    pub fn rename_artboard(
        &mut self,
        entry: &Entry,
        artboard: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (artboard, title) = (artboard.to_owned(), title.to_owned());
        self.run_designs(entry, cx, |designs, path, id| {
            designs.rename_artboard(path, id, artboard, title)
        })
        .unwrap_or_else(|| Err("This design no longer exists".into()))
    }

    pub fn remove_design_artboard(
        &mut self,
        entry: &Entry,
        artboard: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let artboard = artboard.to_owned();
        self.run_designs(entry, cx, |designs, path, id| {
            designs.remove_artboard(path, id, artboard)
        })
        .unwrap_or_else(|| Err("This design no longer exists".into()))
    }

    pub fn delete_design(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some((path, id)) = self
            .projects
            .get(project)
            .and_then(|open| Some((open.path.clone(), open.designs.get(ix)?.id.clone())))
        else {
            return;
        };
        self.run_projects(cx, |runtime| runtime.designs().remove(path, id));
    }
}
