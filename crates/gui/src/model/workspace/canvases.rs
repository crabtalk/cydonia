//! The canvases a project holds. Every write is a `protocol::canvases` call
//! on the runtime; the canvases change on the events it makes.

use crate::model::{
    canvas::Canvas,
    host::{Answered as _, Host},
    project::{HeldCanvas, Machine, ProjectId},
    workspace::{Entry, Member, Workspace},
};
use artifact::kind::Kind;
use bezel::gpui::{Context, Entity, Task};
use protocol::{canvas::Event, canvases};
use std::{collections::HashMap, path::PathBuf};

impl Workspace {
    pub fn canvas_entities(&self) -> Vec<Entity<Canvas>> {
        self.projects
            .iter()
            .flat_map(|project| &project.canvases)
            .map(|held| held.canvas.clone())
            .collect()
    }

    pub fn canvas_entity(&self, entry: &Entry) -> Option<&Entity<Canvas>> {
        let open = self.project(entry.project)?;
        Some(&open.canvases.get(open.canvas_ix(&entry.id)?)?.canvas)
    }

    /// Apply a `canvases` event to the project it is about.
    pub(super) fn apply_canvas(&mut self, machine: Machine, event: Event, cx: &mut Context<Self>) {
        let path = match &event {
            Event::Listed(shelf) => &shelf.project,
            Event::Changed { project, .. }
            | Event::Read { project, .. }
            | Event::Refused { project, .. }
            | Event::Removed { project, .. }
            | Event::Imported { project, .. } => project,
        };
        let id = self.ids.intern(machine, path);
        let Some(ix) = self.project_ix(id) else {
            return;
        };
        let open = &mut self.projects[ix];
        match event {
            Event::Listed(shelf) => {
                let selected = open
                    .canvas
                    .and_then(|ix| open.canvases.get(ix))
                    .map(|held| held.id.clone());
                let mut held: HashMap<String, HeldCanvas> = open
                    .canvases
                    .drain(..)
                    .map(|held| (held.id.clone(), held))
                    .collect();
                open.canvases = shelf
                    .canvases
                    .into_iter()
                    .map(|fresh| {
                        let fresh = artifact::canvas::Canvas::from(fresh);
                        match held.remove(&fresh.id) {
                            Some(kept) => {
                                kept.canvas.update(cx, |canvas, cx| canvas.adopt(fresh, cx));
                                kept
                            }
                            None => HeldCanvas::new(fresh, machine, shelf.project.clone(), cx),
                        }
                    })
                    .collect();
                open.canvas = selected.and_then(|id| open.canvas_ix(&id));
                cx.notify();
            }
            Event::Changed { project, canvas } => {
                let fresh = artifact::canvas::Canvas::from(canvas);
                match open.canvas_ix(&fresh.id) {
                    Some(at) => {
                        open.canvases[at]
                            .canvas
                            .update(cx, |canvas, cx| canvas.adopt(fresh, cx));
                    }
                    None => {
                        open.canvases
                            .insert(0, HeldCanvas::new(fresh, machine, project, cx));
                        open.canvas = open.canvas.map(|at| at + 1);
                    }
                }
                cx.notify();
            }
            Event::Read { canvas, .. } => {
                let fresh = artifact::canvas::Canvas::from(canvas);
                if let Some(at) = open.canvas_ix(&fresh.id) {
                    open.canvases[at]
                        .canvas
                        .update(cx, |canvas, cx| canvas.adopt(fresh, cx));
                    cx.notify();
                }
            }
            Event::Refused { canvas, .. } => {
                if let Some(at) = open.canvas_ix(&canvas.id) {
                    open.canvases[at]
                        .canvas
                        .update(cx, |canvas, cx| canvas.refused(cx));
                }
            }
            Event::Removed { canvas, .. } => {
                let Some(at) = open.canvas_ix(&canvas) else {
                    return;
                };
                open.canvases.remove(at);
                open.canvas = open
                    .canvas
                    .filter(|open| *open != at)
                    .map(|open| if open > at { open - 1 } else { open });
                cx.notify();
            }
            Event::Imported { .. } => {}
        }
    }

    /// The directory of the open project at `project`.
    fn canvas_home(&self, project: usize) -> Result<PathBuf, String> {
        self.projects
            .get(project)
            .map(|open| open.path.clone())
            .ok_or_else(|| "project is no longer open".to_owned())
    }

    pub fn create_canvas(
        &mut self,
        project: usize,
        cx: &mut Context<Self>,
    ) -> Task<Result<Member, String>> {
        if !self.settings.features.canvases {
            return Task::ready(Err("Canvas is switched off.".to_owned()));
        }
        let path = match self.canvas_home(project) {
            Ok(path) => path,
            Err(error) => return Task::ready(Err(error)),
        };
        let (id, machine, create) = (
            self.projects[project].id,
            self.projects[project].machine,
            canvases::Request::create {
                project: path,
                title: String::new(),
                document: Default::default(),
            },
        );
        self.call(machine, create, cx)
            .answered(self, cx, move |_, made, _| match made {
                canvases::Response::create(made) => Ok(Member::new(id, Kind::Canvas, made?.id)),
                _ => Err("the canvas was not made".to_owned()),
            })
    }

    /// Make a canvas of the `.canvas` file at `source` in `project`, on the
    /// runtime's writer; resolves to the canvas made, once the workspace
    /// holds it, or why none was.
    pub fn import_canvas(
        &mut self,
        project: ProjectId,
        source: PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<Result<Member, String>> {
        let asked = self
            .project_ix(project)
            .ok_or_else(|| "project is no longer open".to_owned())
            .and_then(|ix| match self.projects[ix].machine {
                Machine::Local => self.canvas_home(ix),
                Machine::Saved(_) => Err("the project is on another machine".to_owned()),
            })
            .map(|path| {
                Host::ask(cx, Machine::Local, move |ticket| {
                    canvases::Request::import {
                        project: path,
                        source,
                        ticket,
                    }
                })
            });
        cx.spawn(async move |workspace, cx| {
            let answer = asked?
                .await
                .map_err(|_| "the import was dropped".to_owned())?;
            let Event::Imported { canvas, .. } = answer else {
                return Err("the import was not answered".to_owned());
            };
            let made = canvas?;
            workspace
                .update(cx, |workspace, cx| workspace.take_events(cx))
                .map_err(|_| "the window has closed".to_owned())?;
            Ok(Member::new(project, Kind::Canvas, made.id))
        })
    }

    pub fn rename_canvas(&mut self, entry: &Entry, title: String, cx: &mut Context<Self>) {
        if let Some((machine, path)) = self
            .project(entry.project)
            .map(|open| (open.machine, open.path.clone()))
        {
            let rename = canvases::Request::rename {
                project: path,
                canvas: entry.id.clone(),
                title,
            };
            self.call(machine, rename, cx).detach();
        }
    }

    pub fn archive_canvas(
        &mut self,
        entry: &Entry,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some((machine, path)) = self
            .project(entry.project)
            .map(|open| (open.machine, open.path.clone()))
        else {
            return Task::ready(false);
        };
        let archive = canvases::Request::archive {
            project: path,
            canvas: entry.id.clone(),
            archived,
        };
        self.call(machine, archive, cx)
            .answered(self, cx, |this, archived, cx| {
                if !matches!(archived, canvases::Response::archive(true)) {
                    return false;
                }
                this.prune_archived(cx);
                cx.notify();
                true
            })
    }

    pub fn delete_canvas(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some((machine, path, id)) = self.projects.get(project).and_then(|open| {
            Some((
                open.machine,
                open.path.clone(),
                open.canvases.get(ix)?.id.clone(),
            ))
        }) else {
            return;
        };
        let remove = canvases::Request::remove {
            project: path,
            canvas: id,
        };
        self.call(machine, remove, cx).detach();
    }
}
