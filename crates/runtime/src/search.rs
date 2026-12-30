//! Finding text across a project's entries, for a window's search and the
//! MCP tools'. The boards, canvases, designs and films of a project the runtime
//! holds them for, and the articles a window holds open, are searched as the
//! runtime holds them; everything else, sessions included, off disk.

use crate::{
    Runtime, articles::Articles, boards::Boards, canvases::Canvases, designs::Designs, films::Films,
};
use artifact::{
    kind::Kind,
    project::fs,
    search::{self, Block, Item, Match, Query},
};
use protocol::project::Found;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Sender},
    },
};

/// What a window's search looks through.
const KINDS: [Kind; 6] = [
    Kind::Article,
    Kind::Board,
    Kind::Session,
    Kind::Canvas,
    Kind::Design,
    Kind::Film,
];

/// The runtime's entries a search reads, shared with it.
#[derive(Clone)]
pub(crate) struct Searcher {
    articles: Arc<Mutex<Articles>>,
    boards: Arc<Mutex<Boards>>,
    canvases: Arc<Mutex<Canvases>>,
    designs: Arc<Mutex<Designs>>,
    films: Arc<Mutex<Films>>,
}

impl Searcher {
    /// Blocking: send every match of `query` in the entries of `kinds` of the
    /// project at `project` to `found`. Each kind's lock is held only while
    /// its entries are searched.
    pub(crate) fn search(
        &self,
        project: &Path,
        kinds: &[Kind],
        query: &Query,
        found: &Sender<Match>,
    ) {
        let mut held = HashSet::new();
        let mut off_disk = Vec::new();
        for &kind in kinds {
            let shelved = match kind {
                Kind::Article => {
                    let articles = self.articles.lock().unwrap_or_else(PoisonError::into_inner);
                    held.extend(
                        articles
                            .search(project, query, found)
                            .into_iter()
                            .map(|id| Item { kind, id }),
                    );
                    false
                }
                Kind::Board => (self.boards.lock().unwrap_or_else(PoisonError::into_inner))
                    .0
                    .search(project, query, found),
                Kind::Canvas => (self.canvases.lock().unwrap_or_else(PoisonError::into_inner))
                    .0
                    .search(project, query, found),
                Kind::Design => (self.designs.lock().unwrap_or_else(PoisonError::into_inner))
                    .0
                    .search(project, query, found),
                Kind::Film => (self.films.lock().unwrap_or_else(PoisonError::into_inner))
                    .0
                    .search(project, query, found),
                Kind::Session | Kind::Table | Kind::App => false,
            };
            if !shelved {
                off_disk.push(kind);
            }
        }
        search::disk(&fs::Project::new(project), &off_disk, &held, query, found);
    }

    /// Blocking: every entry of the project at `project` holding `query`,
    /// each once with its best match.
    pub(crate) fn found(&self, project: &Path, query: &Query) -> Vec<Found> {
        let (sender, matches) = mpsc::channel();
        self.search(project, &KINDS, query, &sender);
        drop(sender);
        let mut best: HashMap<Item, Match> = HashMap::new();
        for hit in matches {
            if best
                .get(&hit.item)
                .is_none_or(|held| rank(&hit.block) < rank(&held.block))
            {
                best.insert(hit.item.clone(), hit);
            }
        }
        best.into_iter()
            .map(|(item, hit)| {
                let in_title = hit.block == Block::Title;
                Found {
                    root: project.to_path_buf(),
                    kind: item.kind,
                    id: item.id,
                    in_title,
                    snippet: (!in_title).then_some((hit.line, hit.column)),
                }
            })
            .collect()
    }
}

/// Which of two matches in one entry is its best: the title, then the
/// earliest block.
fn rank(block: &Block) -> (u8, usize) {
    match block {
        Block::Title => (0, 0),
        Block::Line(ix) | Block::Chat(ix) => (1, *ix),
        Block::Card(_) | Block::Node(_) => (1, usize::MAX),
    }
}

impl Runtime {
    /// The runtime's entries, as a search reads them.
    pub(crate) fn searcher(&self) -> Searcher {
        Searcher {
            articles: self.articles.clone(),
            boards: self.boards.clone(),
            canvases: self.canvases.clone(),
            designs: self.designs.clone(),
            films: self.films.clone(),
        }
    }
}
