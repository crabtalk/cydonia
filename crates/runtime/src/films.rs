//! The films of the projects the runtime holds, their shots, and every write
//! to them: `protocol::films`, answered by [`Films`].

use crate::shelves::{Kept, Note, Shelves, disk::Disk};
use artifact::{
    error::Error,
    film::{
        self, Film, NewShot, Shot, ShotChange, Take,
        caption::NewCaption,
        sound::{Sound, SoundChange},
    },
    id, label,
    project::{Project as _, fs},
    web::Viewport,
};
use protocol::{
    film::{Event, Held, Shelf},
    films::Handler,
    project::Relabel,
};
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

/// The films of every project the runtime holds, and what their calls changed
/// since the last take.
pub struct Films(pub(crate) Shelves<Film>);

impl Kept for Film {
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
        let _ = Film::seal(self);
    }

    fn holds_the_same(&self, other: &Self) -> bool {
        self.version == other.version
            && self.revisions_loaded == other.revisions_loaded
            && self.sounds_revision == other.sounds_revision
            && self.files == other.files
            && self
                .takes()
                .map(|take| &take.revision)
                .eq(other.takes().map(|take| &take.revision))
    }

    fn read(store: &fs::Project, id: &str) -> Option<Self> {
        store.film(id)
    }

    fn read_all(store: &fs::Project) -> Vec<Self> {
        store.films()
    }

    fn save(store: &fs::Project, record: &mut Self) -> Result<(), Error> {
        store.save_film(record)
    }

    fn remove(store: &fs::Project, id: &str) -> Result<(), Error> {
        store.remove_film(id)
    }
}

impl Films {
    pub(crate) fn new(disk: Disk<Film>) -> Self {
        Self(Shelves::new(disk))
    }

    pub(crate) fn open(&mut self, path: &Path, store: fs::Project) {
        self.0.open(path, store);
    }

    pub(crate) fn close(&mut self, path: &Path) {
        self.0.close(path);
    }

    /// Let the films of every project not open go, to be read again off disk
    /// when next named.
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

    /// The films of the project at `path` held with the revisions of their
    /// shots' pages.
    pub(crate) fn shown(&self, path: &Path) -> Vec<String> {
        self.0.held(path).map_or_else(Vec::new, |(_, held)| {
            held.filter(|film| film.revisions_loaded)
                .map(|film| film.id.clone())
                .collect()
        })
    }

    /// The events made since the last take, in the order they were made.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        self.0
            .take_notes()
            .into_iter()
            .filter_map(|note| match note {
                Note::Listed(project, films) => Some(Event::Listed(Shelf {
                    project,
                    films: films.iter().map(Held::from).collect(),
                })),
                Note::Changed(project, film)
                | Note::Read(project, film)
                | Note::Refused(project, film) => Some(Event::Changed {
                    project,
                    film: Box::new(Held::from(&film)),
                }),
                Note::Removed(project, film) => Some(Event::Removed { project, film }),
                Note::Made(..) => None,
            })
            .collect()
    }

    /// Change film `film` with `edit`, made again over another writer's
    /// change. `edit` answers whether it applied.
    fn write(
        &mut self,
        project: &Path,
        film: &str,
        edit: impl Fn(&mut Film) -> bool + Send + Sync + 'static,
    ) -> bool {
        self.0.write(project, film, true, edit).is_some()
    }

    /// Film `film`, refused where it is not held or holds no shot `shot`.
    fn holding(&mut self, project: &Path, film: &str, shot: &str) -> Result<Shot, String> {
        self.0
            .get(project, film)
            .ok_or_else(|| gone(film))?
            .shot(shot)
            .cloned()
            .ok_or_else(|| {
                Error::NotFound {
                    what: "shot",
                    named: shot.to_owned(),
                }
                .to_string()
            })
    }
}

fn gone(film: &str) -> String {
    format!("film {film} is no longer available")
}

/// The film a path under `.cydonia/` is in, or `None` for the films directory
/// itself.
fn film_of(path: &Path) -> Option<String> {
    let mut parts = path.components().filter_map(|part| match part {
        Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
        _ => None,
    });
    parts.next().filter(|head| head == film::DIR)?;
    parts.next()
}

impl Handler for Films {
    fn list(&mut self, project: PathBuf) -> Result<Vec<Held>, String> {
        Ok(self.0.list(&project)?.iter().map(Held::from).collect())
    }

    fn read(&mut self, project: PathBuf, film: String) -> Option<Held> {
        self.0.get(&project, &film).map(Held::from)
    }

    fn create(&mut self, project: PathBuf, title: String) -> Result<Held, String> {
        let store = self.0.store(&project)?;
        let film = store
            .create_film(&title)
            .map_err(|error| error.to_string())?;
        self.0.add(&project, film.clone())?;
        Ok(Held::from(&film))
    }

    fn copy(
        &mut self,
        project: PathBuf,
        film: String,
        title: String,
        size: Viewport,
    ) -> Result<Held, String> {
        if !Viewport::FILMS.contains(&size) {
            return Err(format!("{size} is not a film's size"));
        }
        let held = self
            .0
            .get(&project, &film)
            .cloned()
            .ok_or_else(|| gone(&film))?;
        let copied = self
            .0
            .store(&project)?
            .copy_film(&held, &title, size)
            .map_err(|error| error.to_string())?;
        self.0.add(&project, copied.clone())?;
        Ok(Held::from(&copied))
    }

    fn rename(&mut self, project: PathBuf, film: String, title: String) -> bool {
        self.write(&project, &film, move |held| {
            held.title = title.clone();
            true
        })
    }

    fn label(&mut self, project: PathBuf, film: String, labels: Vec<String>) -> bool {
        let labels = label::normalize_all(labels);
        self.write(&project, &film, move |held| {
            held.labels = labels.clone();
            true
        })
    }

    fn archive(&mut self, project: PathBuf, film: String, archived: bool) -> bool {
        self.write(&project, &film, move |held| {
            held.archived = archived;
            true
        })
    }

    fn set_size(&mut self, project: PathBuf, film: String, size: Viewport) -> bool {
        Viewport::FILMS.contains(&size)
            && self.write(&project, &film, move |held| {
                held.size = size;
                true
            })
    }

    fn add_shot(
        &mut self,
        project: PathBuf,
        film: String,
        shot: NewShot,
        at: Option<usize>,
    ) -> Result<Shot, String> {
        let NewShot {
            title,
            line,
            length,
        } = shot.checked().map_err(|error| error.to_string())?;
        let size = self.0.get(&project, &film).ok_or_else(|| gone(&film))?.size;
        let (id, take) = self
            .0
            .store(&project)?
            .reserve_shot(&film)
            .map_err(|error| error.to_string())?;
        let shot = Shot {
            id,
            title,
            line,
            length,
            take: Take {
                id: take,
                size,
                length,
                note: String::new(),
                revision: None,
            },
            next: None,
        };
        let added = shot.clone();
        self.write(&project, &film, move |held| {
            if held.shot(&added.id).is_none() {
                let at = at.unwrap_or(usize::MAX).min(held.shots.len());
                held.shots.insert(at, added.clone());
            }
            true
        });
        Ok(shot)
    }

    fn change_shot(
        &mut self,
        project: PathBuf,
        film: String,
        shot: String,
        change: ShotChange,
    ) -> Result<(), String> {
        let change = change.checked().map_err(|error| error.to_string())?;
        self.holding(&project, &film, &shot)?;
        self.write(&project, &film, move |held| held.change(&shot, &change));
        Ok(())
    }

    fn move_shot(
        &mut self,
        project: PathBuf,
        film: String,
        shot: String,
        to: usize,
    ) -> Result<(), String> {
        self.holding(&project, &film, &shot)?;
        self.write(&project, &film, move |held| held.move_shot(&shot, to));
        Ok(())
    }

    fn remake_shot(
        &mut self,
        project: PathBuf,
        film: String,
        shot: String,
    ) -> Result<Shot, String> {
        let mut held = self.holding(&project, &film, &shot)?;
        let next = match held.next.take() {
            Some(next) => Take {
                note: String::new(),
                ..next
            },
            None => Take {
                id: self
                    .0
                    .store(&project)?
                    .copy_take(&film, &shot, &held.take.id)
                    .map_err(|error| error.to_string())?,
                revision: None,
                ..held.take.clone()
            },
        };
        held.next = Some(next.clone());
        self.write(&project, &film, move |film| {
            let Some(shot) = film.shots.iter_mut().find(|held| held.id == shot) else {
                return false;
            };
            shot.next = Some(next.clone());
            true
        });
        Ok(held)
    }

    fn offer_take(
        &mut self,
        project: PathBuf,
        film: String,
        shot: String,
        note: String,
    ) -> Result<(), String> {
        let note = note.trim().to_owned();
        if note.is_empty() {
            return Err("say what is different in it".into());
        }
        if self.holding(&project, &film, &shot)?.next.is_none() {
            return Err(format!("shot {shot} is not being made again"));
        }
        self.write(&project, &film, move |film| {
            let next = film
                .shots
                .iter_mut()
                .find(|held| held.id == shot)
                .and_then(|shot| shot.next.as_mut());
            let Some(next) = next else {
                return false;
            };
            next.note.clone_from(&note);
            true
        });
        Ok(())
    }

    fn choose_take(
        &mut self,
        project: PathBuf,
        film: String,
        shot: String,
        take: String,
        new: bool,
    ) -> Result<(), String> {
        let held = self.holding(&project, &film, &shot)?;
        let left = match (held.next, new) {
            (Some(next), true) if next.id == take => held.take.id,
            (Some(next), false) if next.id == take => next.id,
            _ => return Err(format!("take {take} of shot {shot} is no longer there")),
        };
        let dir = self
            .0
            .store(&project)?
            .film_dir(&film)
            .map_err(|error| error.to_string())?
            .join(&shot)
            .join(left);
        self.write(&project, &film, move |film| film.choose(&shot, &take, new));
        self.0.after(move || {
            let _ = std::fs::remove_dir_all(dir);
        });
        Ok(())
    }

    fn set_captions(
        &mut self,
        project: PathBuf,
        film: String,
        shot: String,
        captions: Vec<NewCaption>,
    ) -> Result<(), String> {
        let captions = captions
            .into_iter()
            .map(NewCaption::checked)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        self.holding(&project, &film, &shot)?;
        self.write(&project, &film, move |held| {
            held.set_captions(&shot, &captions)
        });
        Ok(())
    }

    fn word_caption(
        &mut self,
        project: PathBuf,
        film: String,
        caption: String,
        words: String,
    ) -> bool {
        self.write(&project, &film, move |held| {
            held.word_caption(&caption, &words)
        })
    }

    fn add_sound(&mut self, project: PathBuf, film: String, sound: Sound) -> Result<Sound, String> {
        let mut sound = sound.checked().map_err(|error| error.to_string())?;
        if let Some(shot) = &sound.shot {
            self.holding(&project, &film, shot)?;
        }
        let held = self.0.get(&project, &film).ok_or_else(|| gone(&film))?;
        sound.id = id::suffixed(&id::mint(), |id| held.sound(id).is_some());
        let file = self
            .0
            .store(&project)?
            .film_dir(&film)
            .map_err(|error| error.to_string())?
            .join(film::sound::DIR)
            .join(&sound.file);
        if !file.is_file() {
            return Err(format!("{} is not in the film's sounds", sound.file));
        }
        let added = sound.clone();
        self.write(&project, &film, move |held| {
            if held.sound(&added.id).is_none() {
                held.sounds.push(added.clone());
            }
            true
        });
        Ok(sound)
    }

    fn change_sound(
        &mut self,
        project: PathBuf,
        film: String,
        sound: String,
        change: SoundChange,
    ) -> Result<(), String> {
        let held = self.0.get(&project, &film).ok_or_else(|| gone(&film))?;
        let mut changed = held
            .sound(&sound)
            .cloned()
            .ok_or_else(|| format!("sound {sound} is no longer in the film"))?;
        changed.change(&change);
        changed.checked().map_err(|error| error.to_string())?;
        self.write(&project, &film, move |held| {
            let at = held.sounds.iter_mut().find(|held| held.id == sound);
            at.map(|sound| sound.change(&change)).is_some()
        });
        Ok(())
    }

    fn remove_sound(&mut self, project: PathBuf, film: String, sound: String) -> bool {
        self.write(&project, &film, move |held| {
            let had = held.sounds.len();
            held.sounds.retain(|held| held.id != sound);
            held.sounds.len() < had
        })
    }

    fn remove_file(&mut self, project: PathBuf, film: String, file: String) -> Result<(), String> {
        let held = self.0.get(&project, &film).ok_or_else(|| gone(&film))?;
        let within = held
            .file(&file)
            .ok_or_else(|| format!("{file} is no longer in the film"))?
            .path();
        let path = self
            .0
            .store(&project)?
            .film_dir(&film)
            .map_err(|error| error.to_string())?
            .join(within);
        self.write(&project, &film, move |held| {
            held.remove_file(&file);
            true
        });
        self.0.after(move || {
            let _ = std::fs::remove_file(path);
        });
        Ok(())
    }

    fn remove_shot(&mut self, project: PathBuf, film: String, shot: String) -> Result<(), String> {
        let held = self.holding(&project, &film, &shot)?;
        let dir = self
            .0
            .store(&project)?
            .film_dir(&film)
            .map_err(|error| error.to_string())?
            .join(held.id);
        self.write(&project, &film, move |held| {
            held.remove_shot(&shot);
            true
        });
        self.0.after(move || {
            let _ = std::fs::remove_dir_all(dir);
        });
        Ok(())
    }

    fn remove(&mut self, project: PathBuf, film: String) -> bool {
        self.0.remove(&project, &film)
    }

    fn load_revisions(&mut self, project: PathBuf, film: String) -> bool {
        let Ok(store) = self.0.store(&project) else {
            return false;
        };
        self.0.refresh(&project, &film, |held| {
            store.load_film_revisions(held);
        })
    }

    fn reload(&mut self, project: PathBuf, paths: Option<Vec<PathBuf>>, shown: Vec<String>) {
        let ids = match paths {
            None => None,
            Some(paths) => {
                let mut ids = BTreeSet::new();
                let mut every = false;
                for path in paths.iter().filter(|path| path.starts_with(film::DIR)) {
                    match film_of(path) {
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
                    Some(ids) => ids.iter().filter_map(|id| store.film(id)).collect(),
                    None => store.films(),
                };
                for film in read.iter_mut().filter(|film| shown.contains(&film.id)) {
                    store.load_film_revisions(film);
                }
                (ids, read)
            }),
        );
    }

    fn snapshot(&mut self) -> Vec<Shelf> {
        self.0
            .snapshot()
            .into_iter()
            .map(|(project, films)| Shelf {
                project,
                films: films.iter().map(Held::from).collect(),
            })
            .collect()
    }
}
