//! The canvases of the projects the runtime holds, and every write to them:
//! `protocol::canvases`, answered by [`Canvases`].

use crate::shelves::{Kept, Note, Shelves, disk::Disk};
use artifact::{
    canvas::{Canvas, Document, Edit},
    error::Error,
    label,
    project::{Project as _, fs},
};
use protocol::{
    canvas::{Event, Held, Shelf},
    canvases::Handler,
    project::Relabel,
};
use std::path::{Path, PathBuf};

const STALE: &str = "canvas changed; read it again before editing";

/// The canvases of every project the runtime holds, and what their calls
/// changed since the last take.
pub struct Canvases(pub(crate) Shelves<Canvas>);

impl Kept for Canvas {
    fn id(&self) -> &str {
        &self.id
    }

    fn rebase(&mut self, base: &Self) {
        self.version = base.version.clone();
    }

    fn touched(&self) -> u128 {
        self.touched
    }

    fn touch(&mut self, at: u128) {
        self.touched = at;
    }

    fn labels(&self) -> &[String] {
        &self.labels
    }

    fn labels_mut(&mut self) -> &mut Vec<String> {
        &mut self.labels
    }

    fn seal(&mut self) {
        Canvas::seal(self);
    }

    fn holds_the_same(&self, other: &Self) -> bool {
        self.version == other.version
    }

    fn read(store: &fs::Project, id: &str) -> Option<Self> {
        store.canvas(id)
    }

    fn read_all(store: &fs::Project) -> Vec<Self> {
        store.canvases()
    }

    fn save(store: &fs::Project, record: &mut Self) -> Result<(), Error> {
        store.save_canvas(record)
    }

    fn remove(store: &fs::Project, id: &str) -> Result<(), Error> {
        store.remove_canvas(id)
    }
}

impl Canvases {
    pub(crate) fn new(disk: Disk<Canvas>) -> Self {
        Self(Shelves::new(disk))
    }

    pub(crate) fn open(&mut self, path: &Path, store: fs::Project) {
        self.0.open(path, store);
    }

    pub(crate) fn close(&mut self, path: &Path) {
        self.0.close(path);
    }

    /// Let the canvases of every project not open go, to be read again off
    /// disk when next named.
    pub fn forget_closed(&mut self) {
        self.0.forget_closed();
    }

    /// Whether events wait for a take.
    pub fn changed(&self) -> bool {
        self.0.changed()
    }

    pub(crate) fn land(&mut self) {
        self.0.land();
    }

    pub(crate) fn relabel(&mut self, relabel: &Relabel) {
        self.0.relabel(relabel);
    }

    /// The events made since the last take, in the order they were made.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        self.0
            .take_notes()
            .into_iter()
            .map(|note| match note {
                Note::Listed(project, canvases) => Event::Listed(Shelf {
                    project,
                    canvases: canvases.iter().map(Held::from).collect(),
                }),
                Note::Changed(project, canvas) => Event::Changed {
                    project,
                    canvas: Held::from(&canvas),
                },
                Note::Read(project, canvas) => Event::Read {
                    project,
                    canvas: Held::from(&canvas),
                },
                Note::Refused(project, canvas) => Event::Refused {
                    project,
                    canvas: Held::from(&canvas),
                },
                Note::Removed(project, canvas) => Event::Removed { project, canvas },
                Note::Made(project, ticket, made) => Event::Imported {
                    project,
                    ticket,
                    canvas: made.map(|canvas| Held::from(&canvas)),
                },
            })
            .collect()
    }

    /// Canvas `id` of the project at `project`, where `version` is its
    /// version.
    fn current(&mut self, project: &Path, id: &str, version: &str) -> Result<Canvas, String> {
        let held = self
            .0
            .get(project, id)
            .ok_or_else(|| format!("canvas {id} is no longer available"))?;
        match held.version.as_deref() == Some(version) {
            true => Ok(held.clone()),
            false => Err(STALE.to_owned()),
        }
    }

    fn made(&mut self, project: &Path, made: Result<Canvas, Error>) -> Result<Held, String> {
        let canvas = made.map_err(|error| error.to_string())?;
        self.0.add(project, canvas.clone())?;
        Ok(Held::from(&canvas))
    }
}

impl Handler for Canvases {
    fn list(&mut self, project: PathBuf) -> Result<Vec<Held>, String> {
        Ok(self.0.list(&project)?.iter().map(Held::from).collect())
    }

    fn read(&mut self, project: PathBuf, canvas: String) -> Option<Held> {
        self.0.get(&project, &canvas).map(Held::from)
    }

    fn create(
        &mut self,
        project: PathBuf,
        title: String,
        document: Document,
    ) -> Result<Held, String> {
        let store = self.0.store(&project)?;
        self.made(&project, store.create_canvas(&title, &document))
    }

    fn import(&mut self, project: PathBuf, source: PathBuf, ticket: u64) {
        self.0.make(
            &project,
            ticket,
            Box::new(move |store| {
                store
                    .import_canvas(&source)
                    .map_err(|error| Error::from(error).to_string())
            }),
        );
    }

    fn save(
        &mut self,
        project: PathBuf,
        canvas: String,
        document: Document,
        version: String,
    ) -> Result<Held, String> {
        self.current(&project, &canvas, &version)?;
        let saved = self.0.write(&project, &canvas, false, move |held| {
            held.document = document.clone();
            true
        });
        saved
            .map(|canvas| Held::from(&canvas))
            .ok_or_else(|| format!("canvas {canvas} is no longer available"))
    }

    fn edit(
        &mut self,
        project: PathBuf,
        canvas: String,
        edit: Edit,
        version: String,
    ) -> Result<Held, String> {
        let mut probe = self.current(&project, &canvas, &version)?;
        edit.clone().apply(&mut probe)?;
        let edited = self.0.write(&project, &canvas, true, move |held| {
            edit.clone().apply(held).is_ok()
        });
        edited
            .map(|canvas| Held::from(&canvas))
            .ok_or_else(|| format!("canvas {canvas} is no longer available"))
    }

    fn rename(&mut self, project: PathBuf, canvas: String, title: String) -> bool {
        self.0
            .write(&project, &canvas, true, move |held| {
                held.title = title.clone();
                true
            })
            .is_some()
    }

    fn label(&mut self, project: PathBuf, canvas: String, labels: Vec<String>) -> bool {
        let labels = label::normalize_all(labels);
        self.0
            .write(&project, &canvas, true, move |held| {
                held.labels = labels.clone();
                true
            })
            .is_some()
    }

    fn archive(&mut self, project: PathBuf, canvas: String, archived: bool) -> bool {
        self.0
            .write(&project, &canvas, true, move |held| {
                held.archived = archived;
                true
            })
            .is_some()
    }

    fn remove(&mut self, project: PathBuf, canvas: String) -> bool {
        self.0.remove(&project, &canvas)
    }

    fn reload(&mut self, project: PathBuf) {
        self.0
            .reload(&project, Box::new(|store| (None, store.canvases())));
    }

    fn snapshot(&mut self) -> Vec<Shelf> {
        self.0
            .snapshot()
            .into_iter()
            .map(|(project, canvases)| Shelf {
                project,
                canvases: canvases.iter().map(Held::from).collect(),
            })
            .collect()
    }
}
