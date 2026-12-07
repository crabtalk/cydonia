//! The projects the runtime holds open, the numbers their entries are referred
//! to by, the labels those entries carry, and the tokens their agents spent.
//!
//! Each call puts its [`Event`]s in the outbox, in order, for whoever lists
//! the projects. The labels of every entry change through the events of its
//! own kind.

use crate::{
    Runtime, preferences,
    usage::{self, Logs},
    welcome,
};
use artifact::{
    kind::Kind,
    label,
    project::{Project as _, fs},
    search::Query,
};
use protocol::{
    articles, boards, canvases, designs,
    project::{Event, Project, Relabel},
    projects::Handler,
    sessions,
};
use std::path::{Path, PathBuf};

/// A project the runtime holds open.
pub(crate) struct Open {
    pub(crate) project: Project,
    /// The directory as the filesystem resolves it, read once on open.
    settled: PathBuf,
    pub(crate) store: fs::Project,
}

impl Runtime {
    /// The open project at `path`, or at another path to its directory.
    pub(crate) fn open_ix(&self, path: &Path) -> Option<usize> {
        let at = |path: &Path| {
            self.projects
                .iter()
                .position(|open| open.project.path == path || open.settled == path)
        };
        at(path).or_else(|| at(&path.canonicalize().ok()?))
    }

    /// The open projects, in the order they were opened.
    pub fn projects(&self) -> impl Iterator<Item = &Project> {
        self.projects.iter().map(|open| &open.project)
    }

    /// The store of the project at `path`: the open project's, its registry
    /// shared with every clone, or a store of its own for one not open.
    pub fn store(&self, path: &Path) -> fs::Project {
        match self.open_ix(path) {
            Some(ix) => self.projects[ix].store.clone(),
            None => fs::Project::new(path),
        }
    }

    /// Put what the `projects` calls answered off the runtime's thread in the
    /// outbox.
    pub(crate) fn take_answered(&mut self) {
        self.outbox.projects.extend(self.answered.take());
    }

    /// Open each welcome project the writer has written.
    pub(crate) fn take_welcomed(&mut self) {
        let written: Vec<PathBuf> = self.welcomed.take().flatten().collect();
        for path in written {
            self.open_project(path);
        }
    }

    /// Put `event` in the outbox, and tell the tools which projects are open.
    pub(crate) fn emit_project(&mut self, event: Event) {
        if matches!(event, Event::Opened(_) | Event::Closed(_)) {
            self.offered.set_open(
                self.projects()
                    .map(|project| project.path.clone())
                    .collect(),
            );
        }
        self.outbox.projects.push(event);
    }

    /// Apply `relabel` to every session held in an open project.
    fn relabel_sessions(&mut self, relabel: &Relabel) {
        let changed: Vec<(u64, Vec<String>)> = self
            .sessions
            .values()
            .filter(|held| self.open_ix(&held.state.cwd).is_some())
            .filter_map(|held| Some((held.state.id, relabel.apply(&held.state.labels)?)))
            .collect();
        for (session, labels) in changed {
            sessions::Handler::label(self, session, labels);
        }
    }
}

impl Handler for Runtime {
    fn open_project(&mut self, path: PathBuf) -> Project {
        if let Some(ix) = self.open_ix(&path) {
            return self.projects[ix].project.clone();
        }
        let project = Project::new(path);
        let store = fs::Project::new(&project.path);
        self.projects.push(Open {
            settled: project
                .path
                .canonicalize()
                .unwrap_or_else(|_| project.path.clone()),
            store: store.clone(),
            project: project.clone(),
        });
        self.emit_project(Event::Opened(project.clone()));
        let filed = store.sessions();
        let path = project.path.clone();
        let kept: Vec<String> = filed.iter().map(|summary| summary.id.clone()).collect();
        self.writer.queue(move || {
            let _ = preferences::keep_sessions(&path, kept.iter().map(String::as_str));
        });
        self.restore_filed(project.path.clone(), filed);
        self.watches.watch(project.path.clone(), &store);
        self.articles().open_project(&project.path, store.clone());
        self.boards().open(&project.path, store.clone());
        self.canvases().open(&project.path, store.clone());
        self.designs().open(&project.path, store);
        project
    }

    fn open_welcome(&mut self, path: PathBuf) {
        if path.is_dir() {
            self.open_project(path);
            return;
        }
        self.welcomed.answer_on(&self.writer, move || {
            welcome::write(&path).ok().map(|()| path)
        });
    }

    fn close_project(&mut self, path: PathBuf) {
        let Some(ix) = self.open_ix(&path) else {
            return;
        };
        let open = self.projects.remove(ix);
        self.watches.unwatch(&open.project.path);
        self.tables.forget(&open.project.path);
        self.articles().close_project(&open.project.path);
        self.boards().close(&open.project.path);
        self.canvases().close(&open.project.path);
        self.designs().close(&open.project.path);
        self.emit_project(Event::Closed(open.project.path));
    }

    fn number(&mut self, project: PathBuf, kind: Kind, id: String) -> Option<u64> {
        self.store(&project).number(kind, &id).ok()
    }

    fn label_entry(&mut self, project: PathBuf, kind: Kind, id: String, labels: Vec<String>) {
        let Some(ix) = self.open_ix(&project) else {
            return;
        };
        if kind == Kind::Session {
            if let Some(session) = self.by_record(&id) {
                sessions::Handler::label(self, session, labels);
            }
            return;
        }
        let project = self.projects[ix].project.path.clone();
        match kind {
            Kind::Article => {
                articles::Handler::label(&mut *self.articles(), project, id, labels);
            }
            Kind::Board => {
                boards::Handler::label(&mut *self.boards(), project, id, labels);
            }
            Kind::Canvas => {
                canvases::Handler::label(&mut *self.canvases(), project, id, labels);
            }
            Kind::Design => {
                designs::Handler::label(&mut *self.designs(), project, id, labels);
            }
            Kind::Session | Kind::Table | Kind::App => {}
        }
    }

    fn rename_label(&mut self, from: String, to: String) {
        let Some(to) = label::normalize(&to) else {
            return;
        };
        if from == to {
            return;
        }
        let relabel = Relabel { from, to: Some(to) };
        self.relabel_sessions(&relabel);
        self.articles().relabel(&relabel);
        self.boards().relabel(&relabel);
        self.canvases().relabel(&relabel);
        self.designs().relabel(&relabel);
        self.emit_project(Event::Relabelled(relabel));
    }

    fn delete_label(&mut self, name: String) {
        let relabel = Relabel {
            from: name,
            to: None,
        };
        self.relabel_sessions(&relabel);
        self.articles().relabel(&relabel);
        self.boards().relabel(&relabel);
        self.canvases().relabel(&relabel);
        self.designs().relabel(&relabel);
        self.emit_project(Event::Relabelled(relabel));
    }

    fn restore_article_sessions(&mut self, project: PathBuf, article: String) {
        let Some(ix) = self.open_ix(&project) else {
            return;
        };
        let open = &self.projects[ix];
        let filed = open
            .store
            .sessions()
            .into_iter()
            .filter(|summary| summary.article.as_deref() == Some(article.as_str()))
            .collect();
        self.restore_filed(open.project.path.clone(), filed);
    }

    fn search(&mut self, query: String, ticket: u64) {
        let roots: Vec<PathBuf> = self
            .projects()
            .map(|project| project.path.clone())
            .collect();
        let searcher = self.searcher();
        self.answered.answer_on(&self.files.thread, move || {
            let found = Query::literal(&query).map_or_else(Vec::new, |query| {
                roots
                    .iter()
                    .flat_map(|root| searcher.found(root, &query))
                    .collect()
            });
            Event::Found { ticket, found }
        });
    }

    fn usage(&mut self, days: u32, refresh: bool, ticket: u64) {
        let stores: Vec<fs::Project> = self
            .projects
            .iter()
            .map(|open| open.store.clone())
            .collect();
        let logs = refresh.then(Logs::local);
        self.answered.answer_on(&self.files.thread, move || {
            let today = chrono::Local::now().date_naive();
            let usage = stores
                .iter()
                .try_for_each(|store| logs.as_ref().map_or(Ok(()), |logs| logs.index(store)))
                .and_then(|()| usage::read(&stores, days, today))
                .map_err(|error| format!("{error:#}"));
            Event::Usage { ticket, usage }
        });
    }

    fn snapshot(&mut self) -> Vec<Project> {
        self.projects().cloned().collect()
    }
}
