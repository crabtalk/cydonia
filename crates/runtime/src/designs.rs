//! The designs of the projects the runtime holds, their artboards, and every
//! write to them: `protocol::designs`, answered by [`Designs`].

use crate::shelves::{Kept, Note, Shelves, disk::Disk};
use artifact::{
    design::{self, Artboard, Cell, Design},
    document,
    error::Error,
    label,
    project::{Project as _, fs},
    web::Viewport,
};
use protocol::{
    design::{Event, Held, Shelf},
    designs::Handler,
    project::Relabel,
};
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

/// The designs of every project the runtime holds, and what their calls
/// changed since the last take.
pub struct Designs(pub(crate) Shelves<Design>);

impl Kept for Design {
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
        let _ = Design::seal(self);
    }

    fn holds_the_same(&self, other: &Self) -> bool {
        self.version == other.version
            && self.revisions_loaded == other.revisions_loaded
            && self
                .artboards
                .iter()
                .map(|artboard| &artboard.revision)
                .eq(other.artboards.iter().map(|artboard| &artboard.revision))
    }

    fn read(store: &fs::Project, id: &str) -> Option<Self> {
        store.design(id)
    }

    fn read_all(store: &fs::Project) -> Vec<Self> {
        store.designs()
    }

    fn save(store: &fs::Project, record: &mut Self) -> Result<(), Error> {
        store.save_design(record)
    }

    fn remove(store: &fs::Project, id: &str) -> Result<(), Error> {
        store.remove_design(id)
    }
}

impl Designs {
    pub(crate) fn new(disk: Disk<Design>) -> Self {
        Self(Shelves::new(disk))
    }

    pub(crate) fn open(&mut self, path: &Path, store: fs::Project) {
        self.0.open(path, store);
    }

    pub(crate) fn close(&mut self, path: &Path) {
        self.0.close(path);
    }

    /// Let the designs of every project not open go, to be read again off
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

    /// The designs of the project at `path` held with their artboards'
    /// revisions.
    pub(crate) fn shown(&self, path: &Path) -> Vec<String> {
        self.0.held(path).map_or_else(Vec::new, |(_, held)| {
            held.filter(|design| design.revisions_loaded)
                .map(|design| design.id.clone())
                .collect()
        })
    }

    /// The events made since the last take, in the order they were made.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        self.0
            .take_notes()
            .into_iter()
            .filter_map(|note| match note {
                Note::Listed(project, designs) => Some(Event::Listed(Shelf {
                    project,
                    designs: designs.iter().map(Held::from).collect(),
                })),
                Note::Changed(project, design) => Some(Event::Changed {
                    project,
                    design: Held::from(&design),
                }),
                Note::Read(project, design) | Note::Refused(project, design) => Some(Event::Read {
                    project,
                    design: Held::from(&design),
                }),
                Note::Removed(project, design) => Some(Event::Removed { project, design }),
                Note::Made(..) => None,
            })
            .collect()
    }

    /// Change design `design` with `edit`, made again over another writer's
    /// change.
    fn write(
        &mut self,
        project: &Path,
        design: &str,
        edit: impl Fn(&mut Design) + Send + Sync + 'static,
    ) -> bool {
        self.0
            .write(project, design, true, move |held| {
                edit(held);
                true
            })
            .is_some()
    }

    fn held(&mut self, project: &Path, design: &str) -> Result<Design, String> {
        self.0
            .get(project, design)
            .cloned()
            .ok_or_else(|| format!("design {design} is no longer available"))
    }
}

/// The design a path under `.cydonia/` is in, or `None` for the designs
/// directory itself.
fn design_of(path: &Path) -> Option<String> {
    let mut parts = path.components().filter_map(|part| match part {
        Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
        _ => None,
    });
    parts.next().filter(|head| head == design::DIR)?;
    parts.next()
}

impl Handler for Designs {
    fn list(&mut self, project: PathBuf) -> Result<Vec<Held>, String> {
        Ok(self.0.list(&project)?.iter().map(Held::from).collect())
    }

    fn read(&mut self, project: PathBuf, design: String) -> Option<Held> {
        self.0.get(&project, &design).map(Held::from)
    }

    fn create(&mut self, project: PathBuf, title: String) -> Result<Held, String> {
        let store = self.0.store(&project)?;
        let design = store
            .create_design(&title)
            .map_err(|error| error.to_string())?;
        self.0.add(&project, design.clone())?;
        Ok(Held::from(&design))
    }

    fn rename(&mut self, project: PathBuf, design: String, title: String) -> bool {
        self.write(&project, &design, move |held| held.title = title.clone())
    }

    fn label(&mut self, project: PathBuf, design: String, labels: Vec<String>) -> bool {
        let labels = label::normalize_all(labels);
        self.write(&project, &design, move |held| held.labels = labels.clone())
    }

    fn archive(&mut self, project: PathBuf, design: String, archived: bool) -> bool {
        self.write(&project, &design, move |held| held.archived = archived)
    }

    fn set_viewport(&mut self, project: PathBuf, design: String, viewport: Viewport) -> bool {
        self.write(&project, &design, move |held| held.viewport = viewport)
    }

    fn place(&mut self, project: PathBuf, design: String, cells: Vec<(String, Cell)>) -> bool {
        self.write(&project, &design, move |held| {
            for (artboard, cell) in &cells {
                held.place(artboard, *cell);
            }
        })
    }

    fn add_artboard(
        &mut self,
        project: PathBuf,
        design: String,
        title: String,
        cell: Option<Cell>,
    ) -> Result<Artboard, String> {
        self.held(&project, &design)?;
        let store = self.0.store(&project)?;
        let id = store
            .reserve_artboard(&design)
            .map_err(|error| error.to_string())?;
        let artboard = Artboard::new(id, &title);
        let added = artboard.clone();
        self.write(&project, &design, move |held| {
            if held.artboards.iter().any(|at| at.id == added.id) {
                return;
            }
            held.artboards.push(added.clone());
            if let Some(cell) = cell {
                held.place(&added.id, cell);
            }
        });
        Ok(artboard)
    }

    fn copy_artboard(
        &mut self,
        from: PathBuf,
        from_design: String,
        artboard: String,
        project: PathBuf,
        design: String,
        cell: Option<Cell>,
    ) -> Result<Artboard, String> {
        let original = self
            .held(&from, &from_design)?
            .artboards
            .into_iter()
            .find(|at| at.id == artboard)
            .ok_or_else(|| {
                Error::NotFound {
                    what: "artboard",
                    named: artboard.clone(),
                }
                .to_string()
            })?;
        let source = self
            .0
            .store(&from)?
            .design_dir(&from_design)
            .map_err(|error| error.to_string())?
            .join(&artboard);
        let mut copy = self.add_artboard(project.clone(), design.clone(), original.title, cell)?;
        if !original.note.is_empty() {
            copy.note = original.note.clone();
            self.set_note(
                project.clone(),
                design.clone(),
                copy.id.clone(),
                original.note,
            );
        }
        let target = self
            .0
            .store(&project)?
            .design_dir(&design)
            .map_err(|error| error.to_string())?
            .join(&copy.id);
        self.0.after(move || {
            let _ = document::copy_dir(&source, &target);
        });
        Ok(copy)
    }

    fn rename_artboard(
        &mut self,
        project: PathBuf,
        design: String,
        artboard: String,
        title: String,
    ) -> Result<(), String> {
        self.held(&project, &design)?
            .rename_artboard(&artboard, &title)
            .map_err(|error| error.to_string())?;
        self.0.write(&project, &design, true, move |held| {
            held.rename_artboard(&artboard, &title).is_ok()
        });
        Ok(())
    }

    fn set_note(
        &mut self,
        project: PathBuf,
        design: String,
        artboard: String,
        note: String,
    ) -> bool {
        self.0
            .write(&project, &design, true, move |held| {
                match held.artboards.iter_mut().find(|at| at.id == artboard) {
                    Some(at) => {
                        at.note.clone_from(&note);
                        true
                    }
                    None => false,
                }
            })
            .is_some()
    }

    fn remove_artboard(
        &mut self,
        project: PathBuf,
        design: String,
        artboard: String,
    ) -> Result<(), String> {
        let held = self.held(&project, &design)?;
        if !held.artboards.iter().any(|at| at.id == artboard) {
            return Err(Error::NotFound {
                what: "artboard",
                named: artboard,
            }
            .to_string());
        }
        let dir = self
            .0
            .store(&project)?
            .design_dir(&design)
            .map_err(|error| error.to_string())?
            .join(&artboard);
        self.write(&project, &design, move |held| {
            held.artboards.retain(|at| at.id != artboard);
        });
        self.0.after(move || {
            let _ = std::fs::remove_dir_all(dir);
        });
        Ok(())
    }

    fn remove(&mut self, project: PathBuf, design: String) -> bool {
        self.0.remove(&project, &design)
    }

    fn load_revisions(&mut self, project: PathBuf, design: String) -> bool {
        let Ok(store) = self.0.store(&project) else {
            return false;
        };
        self.0.refresh(&project, &design, |held| {
            store.load_design_revisions(held);
        })
    }

    fn reload(&mut self, project: PathBuf, paths: Option<Vec<PathBuf>>, shown: Vec<String>) {
        let ids = match paths {
            None => None,
            Some(paths) => {
                let mut ids = BTreeSet::new();
                let mut every = false;
                for path in paths.iter().filter(|path| path.starts_with(design::DIR)) {
                    match design_of(path) {
                        Some(id) => {
                            ids.insert(id);
                        }
                        None => every = true,
                    }
                }
                if !every && ids.is_empty() {
                    return;
                }
                (!every).then_some(ids)
            }
        };
        self.0.reload(
            &project,
            Box::new(move |store| {
                let mut read = match &ids {
                    Some(ids) => ids.iter().filter_map(|id| store.design(id)).collect(),
                    None => store.designs(),
                };
                for design in read.iter_mut().filter(|design| shown.contains(&design.id)) {
                    store.load_design_revisions(design);
                }
                (ids, read)
            }),
        );
    }

    fn snapshot(&mut self) -> Vec<Shelf> {
        self.0
            .snapshot()
            .into_iter()
            .map(|(project, designs)| Shelf {
                project,
                designs: designs.iter().map(Held::from).collect(),
            })
            .collect()
    }
}
