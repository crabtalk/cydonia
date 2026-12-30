//! The filesystem backend: a project's own `.cydonia/`, one file per entry.
//!
//! A project here *is* a directory — it is what a session is spawned with as
//! its `cwd`, and moving it moves everything under it — so there is nothing to
//! open and nothing to close, and a [`Project`] is the path and no more.
//!
//! An entry's [`crate::id`] is the name of the file or directory it is in, so
//! nothing here keeps a second map from one to the other — `boards/<id>/` is
//! the whole lookup, and a board handed back can be written again from its id
//! alone.

use crate::{
    article::{self, Article, comments::Comments, properties::Properties},
    board::{self, Board, key},
    canvas::{self as canvas_artifact, Canvas, Document as CanvasDocument},
    design::{self, Artboard, Design},
    document, entry,
    film::{self, Film},
    id,
    kind::Kind,
    project::{
        self, Project as _, layout,
        root::{BOARDS, DIR, Root, SESSIONS},
    },
    session::{chat::AppData, index, number::Number, record::Record, summary::Summary},
    stamp,
    web::Viewport,
};
use anyhow::Result;
use notify::{RecursiveMode, Watcher as _};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::HashSet,
    io::{Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use url::Url;

/// The extension of a session's log: a [`Since`] a line for each save since
/// its file was written whole.
const LOG: &str = "jsonl";

/// How long a log may be, in bytes, before a session is written whole again,
/// unless its file is longer.
const LOG_MIN: u64 = 1024 * 1024;

/// What the one board a project used to be allowed was called.
const LEGACY_BOARD: &str = "board.toml";

/// The project's SQL tables.
pub const DATA: &str = "data.db";

/// The project's bookkeeping: entry numbers.
pub const STATE: &str = "state.db";

/// What [`STATE`] was called before.
const ENTRIES: &str = "entries.db";

/// The release whose files the migrations here replace — the backup they are
/// kept under; see [`crate::backup`].
const REPLACED: &str = "v0_1_26";

/// A project on this disk.
#[derive(Clone)]
pub struct Project {
    root: Root,
    /// The entry registry, opened on the first number asked for and kept
    /// while this value or a clone of it lives. Clones share the one
    /// connection.
    registry: Arc<Mutex<Option<entry::Registry>>>,
}

impl Project {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Root::new(root),
            registry: Arc::new(Mutex::new(None)),
        }
    }

    fn with_registry<T>(&self, act: impl FnOnce(&mut entry::Registry) -> Result<T>) -> Result<T> {
        let mut held = self
            .registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let registry = match held.as_mut() {
            Some(registry) => registry,
            None => held.insert(entry::Registry::open(self.path())?),
        };
        act(registry)
    }

    /// The same directory, made if it is not there, and carrying the
    /// `.gitignore` that keeps the whole of it out of the repo it sits in —
    /// none of what cydonia writes here is the project's source.
    ///
    /// Every path that creates the directory comes through here. A second
    /// `create_dir_all` elsewhere would make it without the ignore file, and
    /// whichever ran first would decide whether the repo sees a database.
    pub fn init(&self) -> std::io::Result<PathBuf> {
        let dir = self.cydonia();
        std::fs::create_dir_all(&dir)?;
        let ignore = dir.join(".gitignore");
        if !ignore.exists() {
            std::fs::write(&ignore, "*\n")?;
        }
        Ok(dir)
    }

    /// [`STATE`], made if it is not there. A project still carrying
    /// `entries.db` has it renamed into place first.
    pub fn state(&self) -> std::io::Result<PathBuf> {
        let dir = self.init()?;
        let state = dir.join(STATE);
        let entries = dir.join(ENTRIES);
        if !state.exists() && entries.exists() {
            let _ = crate::backup::keep(REPLACED, self.path(), Path::new(ENTRIES));
            match std::fs::rename(&entries, &state) {
                // Another connection renamed it first.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                result => result?,
            }
        }
        Ok(state)
    }

    /// A board as it is on disk, in either layout: its directory, or a flat
    /// `boards/<id>.toml` written before boards had directories.
    fn read_board(&self, path: &Path) -> Option<Board> {
        match path.is_dir() {
            true => self.read_board_dir(path),
            false => read_flat_board(path),
        }
    }

    fn read_board_dir(&self, dir: &Path) -> Option<Board> {
        let file = dir.join(layout::BOARD_FILE);
        let body = std::fs::read_to_string(&file).ok()?;
        let mut touched = stamp::of(&file);
        let mut cards = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir.join(layout::CARDS)) {
            for card_dir in entries.flatten().map(|entry| entry.path()) {
                let path = document::content(&card_dir);
                let Some((text, properties)) = read_card_files(&path) else {
                    continue;
                };
                let id = card_dir
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let card = layout::parse_card(&id, &text, &properties);
                touched = touched.max(document::touched(&path));
                cards.push(card);
            }
        }
        let described = document::content(dir);
        let description = std::fs::read_to_string(&described).unwrap_or_default();
        if described.is_file() {
            touched = touched.max(stamp::of(&described));
        }
        let mut board = layout::assemble(&body, cards)?;
        if board.id.is_empty() {
            board.id = stem(dir);
        }
        board.description_version = Some(project::version(description.as_bytes()));
        board.description = description;
        board.touched = touched;
        board.created = stamp::named(&stem(dir));
        board.version = Some(project::version(body.as_bytes()));
        Some(board)
    }

    /// A project used to have one board, in `.cydonia/board.toml`. Give it the
    /// name and the directory the rest are made with, and it is the first of
    /// many.
    fn migrate_board(&self) {
        let old = self.cydonia().join(LEGACY_BOARD);
        let Some(mut board) = read_flat_board(&old) else {
            return;
        };
        let _ = crate::backup::keep(REPLACED, self.path(), Path::new(LEGACY_BOARD));
        if std::fs::create_dir_all(self.boards_dir()).is_err() {
            return;
        }
        board.id = free_board(&self.boards_dir(), stamp::now());
        board.name = board::NAMED.to_owned();
        board.mint_ids();
        self.adopt_assets(&mut board);
        if self.write_board(&mut board).is_ok() {
            let _ = crate::backup::note_legacy_board(REPLACED, self.path(), &board.id);
            let _ = std::fs::remove_file(old);
        }
    }

    /// Move a flat `boards/<id>.toml` into its directory. One whose directory
    /// already exists is left where it is.
    fn migrate_flat(&self, flat: &Path) {
        let id = stem(flat);
        if self.board_dir(&id).exists() {
            return;
        }
        let Some(mut board) = read_flat_board(flat) else {
            return;
        };
        let _ = crate::backup::keep(
            REPLACED,
            self.path(),
            &Path::new(BOARDS).join(format!("{id}.toml")),
        );
        board.id = id;
        board.mint_ids();
        self.adopt_assets(&mut board);
        if self.write_board(&mut board).is_ok() {
            let _ = std::fs::remove_file(flat);
        }
    }

    /// Copy the pictures a card points at in the project's `.cydonia/assets/`
    /// into the card's own `assets/`, and point the card at the copies — see
    /// [`document::adopt_assets`].
    fn adopt_assets(&self, board: &mut Board) {
        let shared = self.assets();
        let dir = self.board_dir(&board.id);
        for card in board
            .columns
            .iter_mut()
            .flat_map(|column| &mut column.cards)
        {
            let Ok(id) = component(&card.id) else {
                continue;
            };
            let own = document::assets(&document::content(&dir.join(layout::CARDS).join(id)));
            card.text = document::adopt_assets(&card.text, &shared, &own);
        }
    }

    /// The document directory `page` of `board` is — see [`layout`].
    pub fn page_dir(&self, board: &str, page: &board::Page) -> PathBuf {
        match page {
            board::Page::Card(card) => self.card_dir(board, card),
            board::Page::Description => self.board_dir(board),
        }
    }

    /// Copy a card's directory to where it is landing on another board, which
    /// may be in another project, so its pictures go with it. Run before
    /// either board is saved: the source's save removes the card's directory.
    pub fn carry_card_files(
        &self,
        board: &str,
        card: &str,
        to: &Project,
        to_board: &str,
        to_card: &str,
    ) -> Result<()> {
        let from = self.card_dir(component(board)?, component(card)?);
        if !from.is_dir() {
            return Ok(());
        }
        let landing = to.card_dir(component(to_board)?, component(to_card)?);
        document::copy_dir(&from, &landing)?;
        Ok(())
    }

    fn migrate_flats(&self) {
        let Ok(entries) = std::fs::read_dir(self.boards_dir()) else {
            return;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_file() && path.extension().is_some_and(|ext| ext == "toml") {
                self.migrate_flat(&path);
            }
        }
    }

    /// Write a board into its directory under an exclusive lock on its
    /// `board.toml`, so two cydonia processes saving one board cannot both
    /// pass the check. The lock is advisory.
    ///
    /// `board.toml` is checked against [`Board::version`] only when this save
    /// changes it; a card file is checked against [`board::Card::version`]
    /// only when this save changes that card. Card files are written before
    /// `board.toml`, and the files of cards it no longer lists are removed
    /// after it.
    fn write_board(&self, board: &mut Board) -> Result<()> {
        let dir = self.board_dir(component(&board.id)?);
        let file = dir.join(layout::BOARD_FILE);
        let cards_dir = dir.join(layout::CARDS);
        if board.version.is_some() && !file.is_file() {
            return Err(crate::error::Error::Stale.into());
        }
        std::fs::create_dir_all(&cards_dir)?;
        let structure = layout::board_toml(board)?;
        let structure_version = project::version(structure.as_bytes());
        let mut lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&file)?;
        lock.lock()?;
        let mut held = String::new();
        lock.read_to_string(&mut held)?;
        let ours = board.version.as_deref() != Some(structure_version.as_str());
        let theirs = board
            .version
            .as_ref()
            .is_some_and(|seen| *seen != project::version(held.as_bytes()));
        if ours && theirs {
            return Err(crate::error::Error::Stale.into());
        }
        let held_ids: HashSet<String> = layout::card_ids(&held);
        let mut writes = Vec::new();
        for card in board.columns.iter().flat_map(|column| &column.cards) {
            if !ours && !held_ids.contains(&card.id) {
                return Err(crate::error::Error::Stale.into());
            }
            let path = document::content(&cards_dir.join(component(&card.id)?));
            let held = read_card_files(&path);
            let held_properties = held.as_ref().map_or("", |(_, properties)| properties);
            let properties = layout::card_properties(card, held_properties);
            let written = layout::card_version(&card.text, properties.as_deref().unwrap_or(""));
            if card.version.as_deref() == Some(written.as_str()) {
                continue;
            }
            if let Some(seen) = &card.version
                && held
                    .as_ref()
                    .map(|(text, properties)| layout::card_version(text, properties))
                    .as_ref()
                    != Some(seen)
            {
                return Err(crate::error::Error::Stale.into());
            }
            writes.push((
                card.id.clone(),
                path,
                card.text.clone(),
                properties,
                written,
            ));
        }
        let described = document::content(&dir);
        let description_version = project::version(board.description.as_bytes());
        let describes = board.description_version.as_deref() != Some(description_version.as_str());
        if describes
            && let Some(seen) = &board.description_version
            && *seen
                != project::version(
                    std::fs::read_to_string(&described)
                        .unwrap_or_default()
                        .as_bytes(),
                )
        {
            return Err(crate::error::Error::Stale.into());
        }
        for (_, path, text, properties, _) in &writes {
            crate::fs::save(path, text)?;
            let beside = document::properties(path);
            match properties {
                Some(properties) => crate::fs::save(&beside, properties)?,
                None => {
                    let _ = std::fs::remove_file(&beside);
                }
            }
        }
        if describes {
            match board.description.is_empty() {
                true => {
                    let _ = std::fs::remove_file(&described);
                }
                false => document::write(&described, &board.description)?,
            }
            board.description_version = Some(description_version);
        }
        if ours {
            lock.set_len(0)?;
            lock.seek(SeekFrom::Start(0))?;
            lock.write_all(structure.as_bytes())?;
            let kept: HashSet<&str> = board
                .columns
                .iter()
                .flat_map(|column| &column.cards)
                .map(|card| card.id.as_str())
                .collect();
            for gone in held_ids.iter().filter(|id| !kept.contains(id.as_str())) {
                if let Ok(gone) = component(gone) {
                    let _ = std::fs::remove_dir_all(cards_dir.join(gone));
                }
            }
            board.version = Some(structure_version);
        }
        for card in board
            .columns
            .iter_mut()
            .flat_map(|column| &mut column.cards)
        {
            if let Some((.., properties, written)) = writes.iter().find(|(id, ..)| *id == card.id) {
                card.version = Some(written.clone());
                card.properties = properties.clone().unwrap_or_default();
            }
        }
        board.touched = stamp::now();
        Ok(())
    }

    /// Every session file in this project by the id it is filed under,
    /// unread.
    pub fn session_files(&self) -> Vec<(String, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(self.sessions_dir()) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .map(|path| (stem(&path), path))
            .collect()
    }

    /// Every article's `content.md` in this project by the article's id,
    /// unread.
    pub fn article_files(&self) -> Vec<(String, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(article::dir(self.path())) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| article::content(&entry.path()))
            .filter(|content| content.is_file())
            .map(|content| (article::id_of(&content), content))
            .collect()
    }

    /// Every board directory in this project by the board's id, unread.
    pub fn board_files(&self) -> Vec<(String, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(self.boards_dir()) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.join(layout::BOARD_FILE).is_file())
            .map(|path| (stem(&path), path))
            .collect()
    }

    /// One board as it is on disk, from its directory: ids it lacks are not
    /// minted and nothing is written back.
    pub fn read_board_file(&self, path: &Path) -> Option<Board> {
        self.read_board(path)
    }

    /// The article whose `content.md` this is.
    pub fn describe_article(&self, content: &Path) -> Option<Article> {
        content.is_file().then(|| self.describe(content))
    }

    pub fn import_canvas(&self, source: &Path) -> Result<Canvas> {
        let mut bundle = canvas_artifact::bundle::Bundle::read(source)?;
        let title = source.file_stem().unwrap_or_default().to_string_lossy();
        let mut canvas = self.create_canvas(&title, &bundle.document)?;
        let result = (|| {
            let relative = Path::new(DIR)
                .join(canvas_artifact::DIR)
                .join(&canvas.id)
                .join("assets");
            bundle.write_assets(self.path(), &relative)?;
            canvas.document = bundle.document;
            self.save_canvas(&mut canvas)?;
            Ok(canvas.clone())
        })();
        if result.is_err() {
            let _ = self.remove_canvas(&canvas.id);
        }
        result
    }

    /// Make the directory of a new artboard of design `design`, whose file
    /// must be written; answers the artboard's id.
    pub fn reserve_artboard(&self, design: &str) -> super::Result<String> {
        let dir = self.design_dir(design)?;
        if !dir.join(design::FILE).is_file() {
            return Err(crate::error::Error::Stale);
        }
        Ok(reserve_directory(&dir)?)
    }

    /// Make the directory of a new shot of film `film` and of its first take,
    /// whose files must be written; answers the shot's id and the take's.
    pub fn reserve_shot(&self, film: &str) -> super::Result<(String, String)> {
        let dir = self.film_dir(film)?;
        if !dir.join(film::FILE).is_file() {
            return Err(crate::error::Error::Stale);
        }
        let shot = reserve_directory(&dir)?;
        let take = reserve_directory(&dir.join(&shot))?;
        Ok((shot, take))
    }

    /// Make the directory of another take of shot `shot` of film `film`, with
    /// the files of take `from`; answers its id.
    pub fn copy_take(&self, film: &str, shot: &str, from: &str) -> super::Result<String> {
        let dir = self.film_dir(film)?.join(component(shot)?);
        let take = reserve_directory(&dir)?;
        document::copy_dir(&dir.join(component(from)?), &dir.join(&take))?;
        Ok(take)
    }

    /// Copy the file at `from` into film `film`, and answer its name there: its
    /// own, or one after it where another file has that. The same file taken
    /// again is the one already there. Refused with
    /// [`crate::error::Error::FilmFile`] for one of no [`film::media::Kind`].
    pub fn add_film_file(&self, film: &str, from: &Path) -> super::Result<String> {
        let dir = self.film_dir(film)?;
        if !dir.join(film::FILE).is_file() {
            return Err(crate::error::Error::Stale);
        }
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let kind = film::media::Kind::of(from).filter(|_| from.is_file());
        let kind = kind.ok_or_else(|| crate::error::Error::FilmFile {
            name: name.clone().into_owned(),
        })?;
        Ok(crate::fs::copy_in(from, &dir.join(kind.dir()), &name)?)
    }

    /// Make a film of its own, titled `title` and `size`, that plays what
    /// `film` does, from copies of its files. Takes not chosen are left out.
    pub fn copy_film(&self, film: &Film, title: &str, size: Viewport) -> super::Result<Film> {
        let from = self.film_dir(&film.id)?;
        let films = self.init()?.join(film::DIR);
        let id = reserve_directory(&films)?;
        let to = films.join(&id);
        let copied = film.copied(id, title, size);
        let dirs = copied.shots.iter().map(film::Shot::dir);
        let made = dirs
            .chain([film::sound::DIR.into(), film::media::DIR.into()])
            .filter(|dir| from.join(dir).is_dir())
            .try_for_each(|dir| document::copy_dir(&from.join(&dir), &to.join(&dir)))
            .map_err(Into::into)
            .and_then(|()| {
                let mut copied = copied;
                copied.number = Some(self.number(Kind::Film, &copied.id)?);
                self.save_film(&mut copied)?;
                Ok(copied)
            });
        if made.is_err() {
            let _ = std::fs::remove_dir_all(&to);
        }
        made
    }

    fn entry_files(&self, dir: &str, filename: &str) -> Vec<(String, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(self.cydonia().join(dir)) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let file = entry.path().join(filename);
                file.is_file()
                    .then(|| (entry.file_name().to_string_lossy().into_owned(), file))
            })
            .collect()
    }

    pub fn canvas_files(&self) -> Vec<(String, PathBuf)> {
        self.entry_files(canvas_artifact::DIR, canvas_artifact::FILE)
    }

    pub(crate) fn design_files(&self) -> Vec<(String, PathBuf)> {
        self.entry_files(design::DIR, design::FILE)
    }

    fn numbered_design(&self, id: &str, file: &Path) -> Option<Design> {
        let mut design = self.read_design_file(id, file)?;
        design.number = self.number(Kind::Design, id).ok();
        Some(design)
    }

    pub(crate) fn read_design_file(&self, id: &str, file: &Path) -> Option<Design> {
        let source = std::fs::read_to_string(file).ok()?;
        let mut design: Design = toml::from_str(&source).ok()?;
        design.id = id.to_owned();
        design.version = Some(project::version(source.as_bytes()));
        design.touched = stamp::of(file);
        Some(design)
    }

    pub(crate) fn film_files(&self) -> Vec<(String, PathBuf)> {
        self.entry_files(film::DIR, film::FILE)
    }

    fn numbered_film(&self, id: &str, file: &Path) -> Option<Film> {
        let mut film = self.read_film_file(id, file)?;
        film.number = self.number(Kind::Film, id).ok();
        Some(film)
    }

    pub(crate) fn read_film_file(&self, id: &str, file: &Path) -> Option<Film> {
        let source = std::fs::read_to_string(file).ok()?;
        let mut film: Film = toml::from_str(&source).ok()?;
        film.id = id.to_owned();
        film.version = Some(project::version(source.as_bytes()));
        film.touched = stamp::of(file);
        Some(film)
    }

    fn canvas_lock(&self, id: &str) -> Result<std::fs::File> {
        entry_lock(&self.cydonia().join(canvas_artifact::DIR), id)
    }

    fn read_canvas(&self, id: &str) -> Option<Canvas> {
        let file = self.canvas_file(id).ok()?;
        let mut canvas: Canvas = std::fs::read_to_string(&file).ok()?.parse().ok()?;
        canvas.id = id.to_owned();
        canvas.created = stamp::named(id);
        canvas.touched = stamp::of(&file);
        canvas.number = self.number(Kind::Canvas, id).ok();
        Some(canvas)
    }

    /// The `content.md` of an article that is here.
    pub fn article_file(&self, id: &str) -> Result<PathBuf> {
        let content = article::content(&article::dir(self.path()).join(component(id)?));
        anyhow::ensure!(content.is_file(), "no article {id}");
        Ok(content)
    }

    fn describe(&self, content: &Path) -> Article {
        let properties = article::properties::all(content);
        let id = article::id_of(content);
        Article {
            created: stamp::named(&id),
            id,
            title: properties.title,
            archived: properties.archived,
            touched: article::touched(content),
            cover: cover_url(content),
            labels: properties.labels,
        }
    }

    /// The draft of session `id`: present, it is the draft, empty for none;
    /// absent, the draft is the one in the record.
    fn draft_file(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(format!("{id}.draft"))
    }

    /// Write `record`'s draft beside the record just written, which carries
    /// none.
    fn settle_draft(&self, record: &Record) -> super::Result<()> {
        let draft = self.draft_file(&record.id);
        if record.draft.is_empty() {
            remove_if_there(&draft)?;
        } else if std::fs::read_to_string(&draft).ok().as_deref() != Some(&record.draft) {
            crate::fs::save(&draft, &record.draft)?;
        }
        Ok(())
    }

    /// The session filed at `file`, one of [`Self::session_files`], with what
    /// its log says since. Its draft is the one in the file, and its id is
    /// empty where the file was written before ids existed.
    ///
    /// A line cut short by a crash is passed over: the next save was made on
    /// the transcript as read without it.
    pub(crate) fn read_session_file(&self, file: &Path) -> Option<Record> {
        // Before the file: a save writing it whole takes the log away after.
        let log = std::fs::read(session_log(file)).unwrap_or_default();
        let mut record: Record = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        for line in log.split(|byte| *byte == b'\n') {
            let Ok(since) = serde_json::from_slice::<Since<Record>>(line) else {
                continue;
            };
            if since.from > record.items.len() {
                break;
            }
            let mut items = record.items;
            items.truncate(since.from);
            items.extend(since.record.items);
            record = Record {
                items,
                ..since.record
            };
        }
        Some(record)
    }

    fn app_data_file(&self, session: &str, call: &str) -> Result<PathBuf> {
        let dir = self.session_apps_dir(component(session)?);
        Ok(dir.join(format!("{}.json", component(call)?)))
    }
}

impl std::ops::Deref for Project {
    type Target = Root;

    fn deref(&self) -> &Root {
        &self.root
    }
}

impl super::Project for Project {
    fn session(&self, id: &str) -> Option<Record> {
        let mut record = self.read_session_file(&self.session_file(id))?;
        record.id = id.to_owned();
        if let Ok(draft) = std::fs::read_to_string(self.draft_file(id)) {
            record.draft = draft;
        }
        record.number = self
            .session_number(id, record.identity.is_some())
            .ok()
            .flatten();
        Some(record)
    }

    fn board(&self, id: &str) -> Option<Board> {
        let id = component(id).ok()?;
        let flat = self.boards_dir().join(format!("{id}.toml"));
        if flat.is_file() {
            self.migrate_flat(&flat);
        }
        let mut board = self.read_board_dir(&self.board_dir(id))?;
        board.number = self.number(Kind::Board, id).ok();
        Some(board)
    }

    fn boards(&self) -> Vec<Board> {
        self.migrate_board();
        self.migrate_flats();
        let Ok(entries) = std::fs::read_dir(self.boards_dir()) else {
            return Vec::new();
        };
        let mut boards: Vec<Board> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .filter_map(|path| self.read_board_dir(&path))
            .collect();
        // A key is unique among a project's boards, so it is settled here,
        // where the whole list is in hand and nothing else can be holding one.
        let mut keys: HashSet<String> = boards
            .iter()
            .map(|board| board.key.clone())
            .filter(|key| !key.is_empty())
            .collect();
        // Anything short of ids is written back now rather than left for the
        // next save. Two reads of the same id-less board mint two different
        // sets, so a board that stayed unwritten would never compare equal to
        // itself and every re-read would report a change nobody made. The
        // write costs one watch event, which finds nothing left to mint.
        for board in &mut boards {
            board.number = self.number(Kind::Board, &board.id).ok();
            let keyed = board.key.is_empty();
            if keyed {
                board.key = key::derive(&board.name, &keys);
                keys.insert(board.key.clone());
            }
            if board.mint_ids() || keyed {
                let _ = self.save_board(board);
            }
        }
        boards.sort_by_key(|board| Reverse(board.touched));
        boards
    }

    fn create_board(
        &self,
        name: &str,
        key: &str,
        view: crate::board::View,
    ) -> super::Result<Board> {
        let dir = self.init()?.join(BOARDS);
        std::fs::create_dir_all(&dir)?;
        let mut board = Board::new(free_board(&dir, stamp::now()), name);
        board.created = stamp::named(&board.id);
        board.view = view;
        // Reading the other boards is also what settles any key they are
        // still missing.
        board.key = key::or_derived(key, &board.name, || {
            self.boards().into_iter().map(|board| board.key).collect()
        });
        board.number = self.number(Kind::Board, &board.id).ok();
        self.save_board(&mut board)?;
        Ok(board)
    }

    fn save_board(&self, board: &mut Board) -> super::Result<()> {
        Ok(self.write_board(board)?)
    }

    fn remove_board(&self, id: &str) -> super::Result<()> {
        std::fs::remove_dir_all(self.board_dir(component(id)?))?;
        self.retire(Kind::Board, id)
    }

    fn sessions(&self) -> Vec<Summary> {
        let Ok(entries) = std::fs::read_dir(self.sessions_dir()) else {
            return Vec::new();
        };
        let mut index = index::Index::open(self).ok();
        let mut files = HashSet::new();
        let mut fresh = Vec::new();
        let mut found: Vec<Summary> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| {
                let file = path.file_name()?.to_string_lossy().into_owned();
                let stamp = index::Stamp::of(&path, &session_log(&path))?;
                files.insert(file.clone());
                if let Some(summary) = index.as_ref().and_then(|index| index.get(&file, stamp)) {
                    return Some(summary);
                }
                let mut record = self.read_session_file(&path)?;
                // Named by its file, for one written before ids existed.
                if record.id.is_empty() {
                    record.id = stem(&path);
                }
                let summary = Summary::from(&record);
                fresh.push((file, stamp, summary.clone()));
                Some(summary)
            })
            .collect();
        if let Some(index) = &mut index {
            let _ = index.update(&fresh, &files);
        }
        for summary in &mut found {
            summary.number = self
                .session_number(&summary.id, summary.identity.is_some())
                .ok()
                .flatten();
        }
        found.sort_by_key(|summary| Reverse(summary.updated));
        found
    }

    /// Nothing is written: a session that never says anything leaves no file.
    ///
    /// Unique within this process — see [`stamp::fresh`] — and clear of any
    /// file already in the directory, which `-2` settles.
    fn create_session(&self) -> super::Result<String> {
        let dir = self.init()?.join(SESSIONS);
        std::fs::create_dir_all(&dir)?;
        Ok(id::suffixed(&stamp::fresh().to_string(), |id| {
            dir.join(format!("{id}.json")).exists()
        }))
    }

    fn save_session(&self, record: &Record) -> super::Result<()> {
        let body = serde_json::to_string_pretty(record)?;
        let file = self.session_file(&record.id);
        crate::fs::save(&file, body)?;
        // After the file: read over the one just written, the log gives the
        // same transcript.
        remove_if_there(&session_log(&file))?;
        self.settle_draft(record)
    }

    fn extend_session(&self, record: &Record, from: usize) -> super::Result<()> {
        let file = self.session_file(&record.id);
        let whole = std::fs::metadata(&file)?.len();
        let log = session_log(&file);
        let long = crate::fs::append_line(&log, &serde_json::to_string(&Since { from, record })?)?;
        if long > whole.max(LOG_MIN)
            && let Some(mut whole) = self.read_session_file(&file)
        {
            whole.id = record.id.clone();
            whole.draft = record.draft.clone();
            return self.save_session(&whole);
        }
        self.settle_draft(record)
    }

    fn save_draft(&self, id: &str, draft: &str) -> super::Result<()> {
        crate::fs::save(&self.draft_file(id), draft)?;
        Ok(())
    }

    fn remove_session(&self, id: &str) -> super::Result<()> {
        let file = self.session_file(id);
        std::fs::remove_file(&file)?;
        let _ = std::fs::remove_file(session_log(&file));
        let _ = std::fs::remove_file(self.draft_file(id));
        let _ = std::fs::remove_dir_all(self.session_apps_dir(id));
        self.retire(Kind::Session, id)
    }

    fn app_data(&self, session: &str, call: &str) -> super::Result<AppData> {
        let body = std::fs::read(self.app_data_file(session, call)?)?;
        Ok(serde_json::from_slice(&body)?)
    }

    fn save_app_data(&self, session: &str, call: &str, data: &AppData) -> super::Result<()> {
        let file = self.app_data_file(session, call)?;
        crate::fs::save(&file, serde_json::to_vec(data)?)?;
        Ok(())
    }

    fn canvases(&self) -> Vec<Canvas> {
        let mut canvases: Vec<_> = self
            .canvas_files()
            .into_iter()
            .filter_map(|(id, _)| self.read_canvas(&id))
            .collect();
        canvases.sort_by_key(|canvas| Reverse(canvas.touched));
        canvases
    }

    fn canvas(&self, id: &str) -> Option<Canvas> {
        self.read_canvas(id)
    }

    fn create_canvas(&self, title: &str, document: &CanvasDocument) -> super::Result<Canvas> {
        let dir = self.init()?.join(canvas_artifact::DIR);
        std::fs::create_dir_all(&dir)?;
        let id = reserve_directory(&dir)?;
        let mut canvas = Canvas::new(id, title, document.clone());
        canvas.number = Some(self.number(Kind::Canvas, &canvas.id)?);
        self.save_canvas(&mut canvas)?;
        Ok(canvas)
    }

    fn save_canvas(&self, canvas: &mut Canvas) -> super::Result<()> {
        let file = self.canvas_file(&canvas.id)?;
        let _lock = self.canvas_lock(&canvas.id)?;
        if let Some(seen) = &canvas.version {
            let held = match std::fs::read(&file) {
                Ok(held) => held,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(crate::error::Error::Stale);
                }
                Err(error) => return Err(error.into()),
            };
            if *seen != project::version(&held) {
                return Err(crate::error::Error::Stale);
            }
        }
        let mut sealed = canvas.clone();
        let body = sealed.seal();
        crate::fs::save(&file, &body)?;
        *canvas = sealed;
        canvas.touched = stamp::of(&file);
        Ok(())
    }

    fn remove_canvas(&self, id: &str) -> super::Result<()> {
        let file = self.canvas_file(id)?;
        let _lock = self.canvas_lock(id)?;
        std::fs::remove_dir_all(file.parent().expect("a canvas file has a directory"))?;
        self.retire(Kind::Canvas, id)
    }

    fn create_design(&self, title: &str) -> super::Result<Design> {
        let dir = self.init()?.join(design::DIR);
        std::fs::create_dir_all(&dir)?;
        let id = reserve_directory(&dir)?;
        let mut design = Design {
            id,
            title: title.into(),
            ..Design::default()
        };
        design.number = Some(self.number(Kind::Design, &design.id)?);
        self.save_design(&mut design)?;
        Ok(design)
    }

    fn designs(&self) -> Vec<Design> {
        let mut designs: Vec<_> = self
            .design_files()
            .into_iter()
            .filter_map(|(id, file)| self.numbered_design(&id, &file))
            .collect();
        designs.sort_by_key(|design| Reverse(design.touched));
        designs
    }

    fn design(&self, id: &str) -> Option<Design> {
        self.numbered_design(id, &self.design_dir(id).ok()?.join(design::FILE))
    }

    fn design_artboard_revision(&self, design: &str, artboard: &str) -> Option<String> {
        let dir = self
            .design_dir(design)
            .ok()?
            .join(component(artboard).ok()?);
        page_revision(&dir)
    }

    fn save_design(&self, design: &mut Design) -> super::Result<()> {
        let file = self.design_dir(&design.id)?.join(design::FILE);
        let _lock = entry_lock(&self.cydonia().join(design::DIR), &design.id)?;
        unchanged(&file, design.version.as_ref())?;
        let mut sealed = design.clone();
        let source = sealed.seal()?;
        crate::fs::save(&file, &source)?;
        *design = sealed;
        design.touched = stamp::of(&file);
        Ok(())
    }

    fn remove_design(&self, id: &str) -> super::Result<()> {
        let _lock = entry_lock(&self.cydonia().join(design::DIR), id)?;
        std::fs::remove_dir_all(self.design_dir(id)?)?;
        self.retire(Kind::Design, id)
    }

    fn add_design_artboard(&self, design: &mut Design, title: &str) -> super::Result<Artboard> {
        let dir = self.design_dir(&design.id)?;
        let id = self.reserve_artboard(&design.id)?;
        let artboard = Artboard::new(id, title);
        design.artboards.push(artboard.clone());
        if let Err(error) = self.save_design(design) {
            design.artboards.pop();
            let _ = std::fs::remove_dir(dir.join(&artboard.id));
            return Err(error);
        }
        Ok(artboard)
    }

    fn remove_design_artboard(&self, design: &mut Design, artboard: &str) -> super::Result<()> {
        let dir = self.design_dir(&design.id)?.join(component(artboard)?);
        let at = design
            .artboards
            .iter()
            .position(|held| held.id == artboard)
            .ok_or_else(|| crate::error::Error::NotFound {
                what: "artboard",
                named: artboard.to_owned(),
            })?;
        let removed = design.artboards.remove(at);
        if let Err(error) = self.save_design(design) {
            design.artboards.insert(at, removed);
            return Err(error);
        }
        match std::fs::remove_dir_all(dir) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn films(&self) -> Vec<Film> {
        let mut films: Vec<_> = self
            .film_files()
            .into_iter()
            .filter_map(|(id, file)| self.numbered_film(&id, &file))
            .collect();
        films.sort_by_key(|film| Reverse(film.touched));
        films
    }

    fn film(&self, id: &str) -> Option<Film> {
        self.numbered_film(id, &self.film_dir(id).ok()?.join(film::FILE))
    }

    fn create_film(&self, title: &str) -> super::Result<Film> {
        let dir = self.init()?.join(film::DIR);
        std::fs::create_dir_all(&dir)?;
        let mut film = Film {
            id: reserve_directory(&dir)?,
            title: title.into(),
            ..Film::default()
        };
        std::fs::create_dir_all(dir.join(&film.id).join(film::sound::DIR))?;
        film.number = Some(self.number(Kind::Film, &film.id)?);
        self.save_film(&mut film)?;
        Ok(film)
    }

    fn film_page_revision(&self, film: &str, dir: &Path) -> Option<String> {
        page_revision(&self.film_dir(film).ok()?.join(dir))
    }

    fn film_sounds_revision(&self, film: &str) -> Option<String> {
        files_revision(&self.film_dir(film).ok()?.join(film::sound::DIR))
    }

    fn film_files(&self, film: &Film) -> Vec<film::media::File> {
        let Ok(dir) = self.film_dir(&film.id) else {
            return Vec::new();
        };
        let mut shots = Vec::new();
        for shot in &film.shots {
            let mut files = Vec::new();
            page_files(&dir, &dir.join(&shot.id), &mut files);
            shots.push((&shot.id, files));
        }
        let mut files = Vec::new();
        for from in [film::media::DIR, film::sound::DIR] {
            let within = dir.join(from);
            let mut held = Vec::new();
            page_files(&within, &within, &mut held);
            files.extend(held.into_iter().filter_map(|(path, at, size)| {
                let name = path.to_str().filter(|_| path.components().count() == 1)?;
                let kind = film::media::Kind::of(&path).filter(|kind| kind.dir() == from)?;
                let copied = |held: &(PathBuf, u128, u64)| {
                    held.2 == size && crate::fs::same(&within.join(&path), &dir.join(&held.0))
                };
                let copies = shots
                    .iter()
                    .filter(|(_, held)| kind != film::media::Kind::Sound && held.iter().any(copied))
                    .map(|(shot, _)| (*shot).clone());
                Some(film::media::File {
                    name: name.to_owned(),
                    kind,
                    revision: project::version(format!("{at}\n{size}").as_bytes()),
                    shots: copies.collect(),
                })
            }));
        }
        files.sort_by_key(|file| file.name.to_lowercase());
        files
    }

    fn save_film(&self, film: &mut Film) -> super::Result<()> {
        let file = self.film_dir(&film.id)?.join(film::FILE);
        let _lock = entry_lock(&self.cydonia().join(film::DIR), &film.id)?;
        unchanged(&file, film.version.as_ref())?;
        let mut sealed = film.clone();
        let source = sealed.seal()?;
        crate::fs::save(&file, &source)?;
        *film = sealed;
        film.touched = stamp::of(&file);
        Ok(())
    }

    fn remove_film(&self, id: &str) -> super::Result<()> {
        let _lock = entry_lock(&self.cydonia().join(film::DIR), id)?;
        std::fs::remove_dir_all(self.film_dir(id)?)?;
        self.retire(Kind::Film, id)
    }

    fn articles(&self) -> Vec<Article> {
        let Ok(entries) = std::fs::read_dir(article::dir(self.path())) else {
            return Vec::new();
        };
        let mut found: Vec<Article> = entries
            .flatten()
            .map(|entry| article::content(&entry.path()))
            .filter(|content| content.is_file())
            .map(|content| self.describe(&content))
            .collect();
        found.sort_by_key(|article| Reverse(article.touched));
        found
    }

    fn article(&self, id: &str) -> Option<Article> {
        self.article_file(id)
            .ok()
            .map(|content| self.describe(&content))
    }

    fn create_article(&self, markdown: &str) -> super::Result<Article> {
        let dir = article::init(self.path())?;
        let landing = article::free(&dir, stamp::now());
        let content = article::content(&landing);
        crate::fs::save(&content, markdown)?;
        let article = self.describe(&content);
        Ok(article)
    }

    fn read_article(&self, id: &str) -> super::Result<String> {
        Ok(std::fs::read_to_string(self.article_file(id)?)?)
    }

    fn write_article(&self, id: &str, markdown: &str) -> super::Result<()> {
        document::write(&self.article_file(id)?, markdown)?;
        Ok(())
    }

    fn comments(&self, id: &str) -> Comments {
        self.article_file(id)
            .map(|content| article::comments::read(&content))
            .unwrap_or_default()
    }

    fn save_comments(&self, id: &str, comments: &Comments) -> super::Result<()> {
        let content = self.article_file(id)?;
        let text = std::fs::read_to_string(&content)?;
        article::comments::save(&content, &text, comments)?;
        Ok(())
    }

    fn properties(&self, id: &str) -> Properties {
        self.article_file(id)
            .map(|content| article::properties::all(&content))
            .unwrap_or_default()
    }

    fn save_properties(&self, id: &str, properties: &Properties) -> super::Result<()> {
        article::properties::save(&self.article_file(id)?, properties)?;
        Ok(())
    }

    fn remove_article(&self, id: &str) -> super::Result<()> {
        article::remove(&self.article_file(id)?)?;
        Ok(())
    }

    fn asset(&self, id: &str, name: &str) -> super::Result<Vec<u8>> {
        let content = self.article_file(id)?;
        Ok(std::fs::read(
            article::assets(&content).join(component(name)?),
        )?)
    }

    fn put_asset(&self, id: &str, name: &str, bytes: &[u8]) -> super::Result<()> {
        let dir = article::assets(&self.article_file(id)?);
        crate::fs::save(&dir.join(component(name)?), bytes)?;
        Ok(())
    }

    /// `.cydonia/` is made the first time a project keeps anything, which can
    /// be long after it was opened — so a project without one is watched
    /// shallowly at its own root, unsettled, where the one event that matters
    /// is the directory appearing.
    fn watch(
        &self,
        knock: impl Fn(Vec<PathBuf>) + Send + Sync + 'static,
    ) -> Option<super::Watching> {
        // The prefix every event is matched against, resolved once. FSEvents
        // reports the real path, so a project reached through a symlink would
        // never match the prefix it was armed with.
        let dir = std::fs::canonicalize(self.path())
            .unwrap_or_else(|_| self.path().to_path_buf())
            .join(DIR);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else {
                    knock(vec![PathBuf::new()]);
                    return;
                };
                if event.need_rescan() || event.paths.is_empty() {
                    knock(vec![PathBuf::new()]);
                    return;
                }
                let paths: Vec<_> = event
                    .paths
                    .iter()
                    .filter(|path| ours(&dir, path))
                    .filter_map(|path| path.strip_prefix(&dir).ok().map(Path::to_path_buf))
                    .collect();
                if !paths.is_empty() {
                    knock(paths);
                }
            })
            .ok()?;
        match watcher.watch(&self.cydonia(), RecursiveMode::Recursive) {
            Ok(()) => Some(super::Watching::new(true, watcher)),
            Err(_) => watcher
                .watch(self.path(), RecursiveMode::NonRecursive)
                .ok()
                .map(|()| super::Watching::new(false, watcher)),
        }
    }

    fn number(&self, kind: Kind, id: &str) -> super::Result<u64> {
        Ok(self.with_registry(|registry| registry.number(kind, id))?)
    }

    fn resolve(&self, kind: Kind, number: u64) -> super::Result<Option<String>> {
        Ok(self.with_registry(|registry| registry.resolve(kind, number))?)
    }

    fn retire(&self, kind: Kind, id: &str) -> super::Result<()> {
        Ok(self.with_registry(|registry| registry.remove(kind, id))?)
    }

    fn session_number(&self, id: &str, agent: bool) -> super::Result<Option<Number>> {
        Ok(self.with_registry(|registry| registry.session(id, agent))?)
    }

    fn number_agent_session(&self, handle: &str, id: &str) -> super::Result<Number> {
        Ok(self.with_registry(|registry| registry.number_agent_session(handle, id))?)
    }

    fn move_agent_session(&self, handle: &str, id: &str) -> super::Result<Option<Number>> {
        Ok(self.with_registry(|registry| registry.move_agent_session(handle, id))?)
    }

    fn former_sessions(&self, id: &str) -> super::Result<Vec<Number>> {
        Ok(self.with_registry(|registry| registry.former_sessions(id))?)
    }

    fn resolve_session(&self, number: &Number) -> super::Result<Option<String>> {
        Ok(self.with_registry(|registry| registry.resolve_session(number))?)
    }
}

/// The file's own name, which is what an entry made before ids was called.
fn stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map_or_else(id::mint, str::to_owned)
}

/// The log beside the session file at `file`.
pub(crate) fn session_log(file: &Path) -> PathBuf {
    file.with_extension(LOG)
}

/// A session as one save left it, its items those from `from` on.
#[derive(Serialize, Deserialize)]
struct Since<R> {
    from: usize,
    record: R,
}

fn remove_if_there(file: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// What a path [`Project::watch`] knocks with names: a path under `.cydonia/`,
/// relative to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Touched {
    Articles,
    /// The board in `boards/<id>/`.
    Board(String),
    /// The boards directory itself, or a board in the flat layout.
    Boards,
    Canvases,
    Designs,
    Films,
    /// The SQL tables.
    Data,
    /// `.cydonia/` itself, or a path the platform could not name.
    Everything,
}

impl Touched {
    pub fn of(path: &Path) -> Self {
        let mut parts = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy());
        let Some(head) = parts.next() else {
            return Self::Everything;
        };
        match head.as_ref() {
            article::DIR => Self::Articles,
            canvas_artifact::DIR => Self::Canvases,
            design::DIR => Self::Designs,
            film::DIR => Self::Films,
            BOARDS => match parts.next() {
                Some(id) if !id.ends_with(".toml") => Self::Board(id.into_owned()),
                _ => Self::Boards,
            },
            head if head.starts_with(DATA) => Self::Data,
            _ => Self::Everything,
        }
    }
}

/// Whether a path that moved under `dir` (a project's `.cydonia/`) is one this
/// backend reads back.
///
/// Sessions are left out: the app writes a transcript on every frame of a
/// streaming turn, so a watch that covered them would be a watch on itself.
pub fn ours(dir: &Path, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(dir) else {
        // Outside `.cydonia/`, where the only thing worth a knock is the
        // directory itself coming into existence.
        return path == dir;
    };
    let Some(head) = rest.components().next() else {
        return true;
    };
    if crate::fs::is_temporary(path) {
        return false;
    }
    let head = head.as_os_str().to_string_lossy();
    if [
        article::DIR,
        BOARDS,
        canvas_artifact::DIR,
        design::DIR,
        film::DIR,
    ]
    .contains(&head.as_ref())
    {
        return true;
    }
    // The database, and the log a commit actually lands in — it runs in WAL,
    // so the file itself only moves at a checkpoint. `-shm` is left out: the
    // reader's shared index is written on every read, so a watch on it would
    // knock on the app's own re-reads and never settle.
    let Some(tail) = head.strip_prefix(DATA) else {
        return false;
    };
    matches!(tail, "" | "-wal" | "-journal")
}

/// The cover beside a document, as the `file://` it is. wasm32 has no file
/// URLs, and no cover.
#[cfg(not(target_family = "wasm"))]
fn cover_url(content: &Path) -> Option<Url> {
    article::cover::of(content).and_then(|path| Url::from_file_path(path).ok())
}

#[cfg(target_family = "wasm")]
fn cover_url(_: &Path) -> Option<Url> {
    None
}

fn reserve_directory(dir: &Path) -> Result<String> {
    let mut next = stamp::now();
    loop {
        let id = stamp::free(next, |id| dir.join(id).exists());
        match std::fs::create_dir(dir.join(&id)) {
            Ok(()) => return Ok(id),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => next += 1,
            Err(error) => return Err(error.into()),
        }
    }
}

fn entry_lock(dir: &Path, id: &str) -> Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!(".{}.lock", component(id)?)))?;
    lock.lock()?;
    Ok(lock)
}

/// What names the content of the page in `dir`; `None` with no `index.html`.
fn page_revision(dir: &Path) -> Option<String> {
    if !dir.join(design::INDEX).is_file() {
        return None;
    }
    files_revision(dir)
}

/// What names the content of the files under `dir`; `None` with none.
fn files_revision(dir: &Path) -> Option<String> {
    let mut files = Vec::new();
    page_files(dir, dir, &mut files);
    files.sort_unstable();
    (!files.is_empty()).then(|| project::version(format!("{files:?}").as_bytes()))
}

/// Refuse with [`crate::error::Error::Stale`] where `file` is no longer at
/// version `seen`.
fn unchanged(file: &Path, seen: Option<&String>) -> super::Result<()> {
    let Some(seen) = seen else {
        return Ok(());
    };
    let now = std::fs::read(file)
        .ok()
        .map(|bytes| project::version(&bytes));
    match now.as_ref() == Some(seen) {
        true => Ok(()),
        false => Err(crate::error::Error::Stale),
    }
}

fn page_files(root: &Path, dir: &Path, files: &mut Vec<(PathBuf, u128, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            page_files(root, &path, files);
        } else if kind.is_file()
            && !crate::fs::is_temporary(&path)
            && let (Ok(relative), Ok(meta)) = (path.strip_prefix(root), entry.metadata())
        {
            files.push((
                relative.to_path_buf(),
                meta.modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |time| time.as_nanos()),
                meta.len(),
            ));
        }
    }
}

/// An id or asset name as one path component, refused where it would reach
/// outside the directory it names something in.
pub(crate) fn component(name: &str) -> Result<&str> {
    anyhow::ensure!(
        !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\']),
        "{name:?} is not a name"
    );
    Ok(name)
}

/// This millisecond's file, or the first after it that is not taken. Two
/// boards made inside one millisecond is the only way that happens.
/// A card's `content.md` and its `properties.toml`, empty where that file is
/// missing. `None` for a card with no `content.md`.
fn read_card_files(content: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(content).ok()?;
    let properties = std::fs::read_to_string(document::properties(content)).unwrap_or_default();
    Some((text, properties))
}

/// A board id no directory or flat file under `dir` is using.
fn free_board(dir: &Path, stamp: u128) -> String {
    stamp::free(stamp, |id| {
        dir.join(id).exists() || dir.join(format!("{id}.toml")).exists()
    })
}

/// A board written whole into one TOML file, its cards inline: the layout
/// before boards had directories.
fn read_flat_board(path: &Path) -> Option<Board> {
    let body = std::fs::read_to_string(path).ok()?;
    let mut board: Board = toml::from_str(&body).ok()?;
    board.touched = stamp::of(path);
    board.created = stamp::named(&stem(path));
    if board.id.is_empty() {
        board.id = stem(path);
    }
    Some(board)
}
