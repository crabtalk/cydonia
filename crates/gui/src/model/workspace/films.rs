//! The films a project holds. Every write is a
//! `protocol::films` call on the runtime; the films change on the events
//! it makes.

use crate::model::{
    host::Answered as _,
    project::{HeldFilm, Machine},
    workspace::{Entry, Member, Workspace},
};
use artifact::{
    film::{Film, ShotChange, sound::SoundChange},
    kind::Kind,
    project::fs,
    web::Viewport,
};
use bezel::gpui::{Context, Entity, Task};
use protocol::{film::Event, films};
use std::{collections::HashMap, path::PathBuf};

impl Workspace {
    pub fn new_film(
        &mut self,
        project: usize,
        cx: &mut Context<Self>,
    ) -> Task<Result<Member, String>> {
        if !self.settings.features.films {
            return Task::ready(Err("Films are switched off.".into()));
        }
        let Some(open) = self.projects.get(project) else {
            return Task::ready(Err("project is no longer open".into()));
        };
        let (id, machine, create) = (
            open.id,
            open.machine,
            films::Request::create {
                project: open.path.clone(),
                title: String::new(),
            },
        );
        self.call(machine, create, cx)
            .answered(self, cx, move |_, made, _| match made {
                films::Response::create(made) => Ok(Member::new(id, Kind::Film, made?.id)),
                _ => Err("the film was not made".into()),
            })
    }

    pub fn film_entities(&self) -> Vec<Entity<Film>> {
        self.projects
            .iter()
            .flat_map(|project| &project.films)
            .map(|held| held.film.clone())
            .collect()
    }

    pub fn film_entity(&self, entry: &Entry) -> Option<&Entity<Film>> {
        let project = self.project(entry.project)?;
        Some(&project.films.get(project.film_ix(&entry.id)?)?.film)
    }

    /// Apply a `films` event to the project it is about.
    pub(super) fn apply_film(&mut self, machine: Machine, event: Event, cx: &mut Context<Self>) {
        let path = match &event {
            Event::Listed(shelf) => &shelf.project,
            Event::Changed { project, .. } | Event::Removed { project, .. } => project,
        };
        let id = self.ids.intern(machine, path);
        let Some(ix) = self.project_ix(id) else {
            return;
        };
        let archived = |film: &Entity<Film>, fresh: &Film, cx: &Context<Self>| {
            film.read(cx).archived != fresh.archived
        };
        let open = &mut self.projects[ix];
        let mut prune = false;
        match event {
            Event::Listed(shelf) => {
                let selected = open
                    .film
                    .and_then(|ix| open.films.get(ix))
                    .map(|held| held.id.clone());
                let mut held: HashMap<String, HeldFilm> = open
                    .films
                    .drain(..)
                    .map(|held| (held.id.clone(), held))
                    .collect();
                open.films = shelf
                    .films
                    .into_iter()
                    .map(|fresh| {
                        let fresh = Film::from(fresh);
                        match held.remove(&fresh.id) {
                            Some(kept) => {
                                kept.film.update(cx, |held, cx| {
                                    if *held != fresh {
                                        *held = fresh;
                                        cx.notify();
                                    }
                                });
                                kept
                            }
                            None => HeldFilm::new(fresh, cx),
                        }
                    })
                    .collect();
                open.film = selected.and_then(|id| open.film_ix(&id));
                cx.notify();
            }
            Event::Changed { film, .. } => {
                let fresh = Film::from(*film);
                match open.film_ix(&fresh.id) {
                    Some(at) => {
                        let held = &open.films[at].film;
                        prune = archived(held, &fresh, cx);
                        held.update(cx, |held, cx| {
                            if *held != fresh {
                                *held = fresh;
                                cx.notify();
                            }
                        });
                    }
                    None => {
                        open.films.insert(0, HeldFilm::new(fresh, cx));
                        open.film = open.film.map(|at| at + 1);
                    }
                }
                cx.notify();
            }
            Event::Removed { film, .. } => {
                let Some(at) = open.film_ix(&film) else {
                    return;
                };
                open.films.remove(at);
                open.film = open
                    .film
                    .filter(|open| *open != at)
                    .map(|open| if open > at { open - 1 } else { open });
                cx.notify();
            }
        }
        if prune {
            self.prune_archived(cx);
        }
    }

    /// Make `films` call `request` on the machine, made of the path of the
    /// project of the film `entry` names and its id, then apply the events
    /// it made. `None` where its project is not open.
    fn call_films(
        &mut self,
        entry: &Entry,
        cx: &mut Context<Self>,
        request: impl FnOnce(PathBuf, String) -> films::Request,
    ) -> Option<Task<films::Response>> {
        let open = self.project(entry.project)?;
        let (machine, path) = (open.machine, open.path.clone());
        Some(self.call(machine, request(path, entry.id.clone()), cx))
    }

    /// Read the revisions of the film's pages, where they are not yet.
    pub fn load_film(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let Some(held) = self.film_entity(entry) else {
            return;
        };
        if held.read(cx).revisions_loaded {
            return;
        }
        if let Some(loaded) = self.call_films(entry, cx, |project, film| {
            films::Request::load_revisions { project, film }
        }) {
            loaded.detach();
        }
    }

    /// Copy the files at `paths` into the film. Answers why the ones not taken
    /// were not, or `Ok` where all were.
    pub fn add_film_files(
        &mut self,
        entry: &Entry,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let Some(open) = self.project(entry.project) else {
            return Task::ready(Err("project is no longer open".into()));
        };
        if open.machine != Machine::Local {
            return Task::ready(Err(
                "This film is on another machine, and files can only be dropped on films of this one."
                    .into(),
            ));
        }
        let (store, film) = (fs::Project::new(&open.path), entry.id.clone());
        let copied = cx.background_executor().spawn(async move {
            let refused = paths
                .iter()
                .filter_map(|path| store.add_film_file(&film, path).err());
            refused.map(|error| error.to_string()).collect::<Vec<_>>()
        });
        let entry = entry.clone();
        copied.answered(self, cx, move |this, refused, cx| {
            if let Some(read) = this.call_films(&entry, cx, |project, film| {
                films::Request::load_revisions { project, film }
            }) {
                read.detach();
            }
            match refused.is_empty() {
                true => Ok(()),
                false => Err(refused.join("\n")),
            }
        })
    }

    pub fn rename_film(&mut self, entry: &Entry, title: String, cx: &mut Context<Self>) {
        if let Some(renamed) = self.call_films(entry, cx, |project, film| films::Request::rename {
            project,
            film,
            title,
        }) {
            renamed.detach();
        }
    }

    pub fn archive_film(
        &mut self,
        entry: &Entry,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(archive) = self.call_films(entry, cx, |project, film| films::Request::archive {
            project,
            film,
            archived,
        }) else {
            return Task::ready(false);
        };
        archive.answered(self, cx, |_, archived, _| {
            matches!(archived, films::Response::archive(true))
        })
    }

    pub fn set_film_size(&mut self, entry: &Entry, size: Viewport, cx: &mut Context<Self>) {
        if let Some(set) = self.call_films(entry, cx, |project, film| films::Request::set_size {
            project,
            film,
            size,
        }) {
            set.detach();
        }
    }

    /// Have shot `shot` play for `length` milliseconds. Its page stays as it
    /// was made.
    pub fn set_shot_length(
        &mut self,
        entry: &Entry,
        shot: String,
        length: u32,
        cx: &mut Context<Self>,
    ) {
        let change = ShotChange {
            length: Some(length),
            ..ShotChange::default()
        };
        if let Some(set) = self.call_films(entry, cx, |project, film| films::Request::change_shot {
            project,
            film,
            shot,
            change,
        }) {
            set.detach();
        }
    }

    pub fn move_shot(&mut self, entry: &Entry, shot: String, to: usize, cx: &mut Context<Self>) {
        if let Some(moved) = self.call_films(entry, cx, |project, film| films::Request::move_shot {
            project,
            film,
            shot,
            to,
        }) {
            moved.detach();
        }
    }

    /// Settle shot `shot`'s next take `take`: play it, with `new`, or keep
    /// the one before.
    pub fn choose_take(
        &mut self,
        entry: &Entry,
        shot: String,
        take: String,
        new: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(chosen) =
            self.call_films(entry, cx, |project, film| films::Request::choose_take {
                project,
                film,
                shot,
                take,
                new,
            })
        {
            chosen.detach();
        }
    }

    /// Have caption `caption` say `words`, or take it out where they are
    /// empty.
    pub fn word_caption(
        &mut self,
        entry: &Entry,
        caption: String,
        words: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(worded) =
            self.call_films(entry, cx, |project, film| films::Request::word_caption {
                project,
                film,
                caption,
                words,
            })
        {
            worded.detach();
        }
    }

    pub fn change_sound(
        &mut self,
        entry: &Entry,
        sound: String,
        change: SoundChange,
        cx: &mut Context<Self>,
    ) {
        if let Some(changed) =
            self.call_films(entry, cx, |project, film| films::Request::change_sound {
                project,
                film,
                sound,
                change,
            })
        {
            changed.detach();
        }
    }

    pub fn remove_sound(&mut self, entry: &Entry, sound: String, cx: &mut Context<Self>) {
        if let Some(removed) =
            self.call_films(entry, cx, |project, film| films::Request::remove_sound {
                project,
                film,
                sound,
            })
        {
            removed.detach();
        }
    }

    /// Delete file `file` of the film, by its name, and take out the sounds
    /// that play it.
    pub fn remove_film_file(
        &mut self,
        entry: &Entry,
        file: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let file = file.to_owned();
        let Some(removed) =
            self.call_films(entry, cx, |project, film| films::Request::remove_file {
                project,
                film,
                file,
            })
        else {
            return Task::ready(Err("project is no longer open".into()));
        };
        removed.answered(self, cx, |_, removed, _| match removed {
            films::Response::remove_file(removed) => removed,
            _ => Err("the file was not deleted".into()),
        })
    }

    pub fn delete_film(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some((machine, path, id)) = self.projects.get(project).and_then(|open| {
            Some((
                open.machine,
                open.path.clone(),
                open.films.get(ix)?.id.clone(),
            ))
        }) else {
            return;
        };
        let remove = films::Request::remove {
            project: path,
            film: id,
        };
        self.call(machine, remove, cx).detach();
    }
}
