//! What a written reference, `[project]#ref[:from[-to] | #anchor]`, names
//! among the open projects — see [`artifact::reference`].

use crate::model::{
    article::Disk,
    project::{Machine, Project, ProjectId},
    workspace::{Showing, Workspace},
};
use artifact::{
    article::anchor,
    board::{
        Board,
        blocking::{Found, Shelf},
    },
    error::Error,
    kind::Kind,
    reference::{self, Span, Target, Within},
    session::number::Number,
    table,
};
use bezel::gpui::{App, Entity, Global, WeakEntity};
use protocol::agent::Identity;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

/// An entry a reference resolved to.
pub struct Resolved {
    pub project: ProjectId,
    pub showing: Showing,
    pub kind: Kind,
    pub number: Number,
    pub part: Option<Part>,
    /// The entry's own title, empty where it has none.
    pub title: String,
}

/// The part of an entry a reference names after its number.
#[derive(Clone)]
pub enum Part {
    /// A run of a session's turns.
    Turns(Span),
    /// One of a board's cards.
    Card(Card),
    /// The blocks of an article a run of its lines or a heading's section
    /// covers.
    Passage(Passage),
    /// One of a table's sheets.
    Sheet(Sheet),
}

/// A table's sheet a reference names, and the range of its cells.
#[derive(Clone)]
pub struct Sheet {
    pub id: u32,
    pub name: String,
    pub range: Option<table::Range>,
}

#[derive(Clone)]
pub struct Passage {
    /// The blocks, numbered as the article's editor numbers them.
    pub blocks: Range<usize>,
    /// The bytes of [`Disk::text`] the blocks were parsed from.
    pub source: Range<usize>,
    pub disk: Rc<Disk>,
    /// What the reference named: `lines 5-7`, or the heading's text.
    pub label: String,
}

#[derive(Clone)]
pub struct Card {
    pub id: String,
    /// `DEV-12`, as the board writes it.
    pub handle: String,
    pub text: String,
}

impl Passage {
    pub fn markdown(&self) -> &str {
        &self.disk.text[self.source.clone()]
    }
}

/// The workspace, for readers handed only `&App` — a link preview.
struct Current(WeakEntity<Workspace>);

impl Global for Current {}

impl Workspace {
    /// Nothing for an entry without a number yet.
    pub fn link_of(&self, project: ProjectId, showing: &Showing, cx: &App) -> Option<String> {
        self.link_within(project, showing, None, cx)
    }

    /// [`Self::link_of`], to the part `within` names.
    pub fn link_within(
        &self,
        project: ProjectId,
        showing: &Showing,
        within: Option<Within<'_>>,
        cx: &App,
    ) -> Option<String> {
        let project = self.project(project)?;
        let number = project.facts(showing, cx)?.number?;
        let name = reference::project_name(&project.path)?;
        let mut named = number.reference(Some(&name), None);
        if let Target::Entry { within: part, .. } = &mut named.target {
            *part = within;
        }
        Some(named.link())
    }

    /// Make this workspace the one [`resolve_in`] reads.
    pub fn install(this: &Entity<Self>, cx: &mut App) {
        cx.set_global(Current(this.downgrade()));
    }

    /// The entry a reference names, or why it names none. A reference with
    /// no project is read in the active one.
    pub fn resolve(&self, text: &str, cx: &App) -> Result<Resolved, String> {
        self.resolve_from(text, None, cx)
    }

    pub fn resolve_from(
        &self,
        text: &str,
        home: Option<ProjectId>,
        cx: &App,
    ) -> Result<Resolved, String> {
        let (mut resolved, within) = self.entry_from(text, home, cx)?;
        resolved.part = match (within, &resolved.showing) {
            (None, _) => resolved.part,
            (Some(Within::Span(turns)), Showing::Session(_)) => Some(Part::Turns(turns)),
            (Some(Within::Sheet { id, range }), Showing::Table(key)) => {
                let sheet = self
                    .project(resolved.project)
                    .and_then(|project| project.tables.get(project.table_ix(key)?))
                    .and_then(|held| {
                        let sheets = &held.table.read(cx).record.sheets;
                        match id {
                            Some(id) => sheets.iter().find(|sheet| u64::from(sheet.id) == id),
                            None => sheets.first(),
                        }
                        .map(|sheet| Sheet {
                            id: sheet.id,
                            name: sheet.name.clone(),
                            range,
                        })
                    })
                    .ok_or_else(|| format!("{text} names a sheet the table does not have"))?;
                Some(Part::Sheet(sheet))
            }
            (Some(within), Showing::Article(id)) => {
                let article = self
                    .project(resolved.project)
                    .and_then(|project| project.articles.iter().find(|article| &article.id == id));
                let disk = article.map(|article| article.disk(cx)).unwrap_or_default();
                Some(Part::Passage(passage(disk, within, text)?))
            }
            (Some(_), _) => unreachable!("refused by `reference::fits`"),
        };
        Ok(resolved)
    }

    /// [`Self::resolve`] with the part of an article or a session it names
    /// left out. Reads no article's text.
    pub fn resolve_entry(&self, text: &str, cx: &App) -> Result<Resolved, String> {
        self.entry_from(text, None, cx)
            .map(|(resolved, _)| resolved)
    }

    /// The entry a reference names, with a card's part, and the part of an
    /// article or a session it names.
    fn entry_from<'a>(
        &self,
        text: &'a str,
        home: Option<ProjectId>,
        cx: &App,
    ) -> Result<(Resolved, Option<Within<'a>>), String> {
        let Some(reference) = reference::parse(text) else {
            return Err(format!("{text} is not a reference"));
        };
        let Some(project) = self.named_project(reference.project, home) else {
            return Err(Error::NoProjectNamed {
                name: reference.project.unwrap_or_default().to_owned(),
                open: self.projects.iter().map(|open| open.path.clone()).collect(),
            }
            .to_string());
        };
        let (number, within) = match reference.target {
            Target::Entry { number, within } => (Number::project(number), within),
            Target::Card { key, handle } => {
                return Ok((card(project, key, handle, text, cx)?, None));
            }
            Target::Agent {
                handle,
                session: Some((number, turns)),
            } => (Number::agent(handle, number), turns.map(Within::Span)),
            Target::Agent { session: None, .. } => {
                return Err(format!("{text} names an agent, not an entry"));
            }
        };
        let found = project.entries(cx).find_map(|entry| {
            let held = entry.number?;
            (held == number || entry.former.contains(&number)).then_some((
                entry.showing,
                entry.title,
                held,
            ))
        });
        let Some((showing, title, number)) = found else {
            return Err(Error::NotFound {
                what: "entry",
                named: text.to_owned(),
            }
            .to_string());
        };
        let kind = showing.kind();
        reference::fits(text, kind, within).map_err(|e| e.to_string())?;
        let resolved = Resolved {
            project: project.id,
            showing,
            kind,
            number,
            part: None,
            title,
        };
        Ok((resolved, within))
    }

    /// The agent identity `text` names, with its machine: the one with its
    /// handle working in the project it names, or the active one, else the one
    /// there that had it before. Nothing for text naming no agent.
    pub fn agent_named(&self, text: &str) -> Option<(Machine, &Identity)> {
        let reference = reference::parse(text)?;
        let Target::Agent {
            handle,
            session: None,
        } = reference.target
        else {
            return None;
        };
        let project = self.named_project(reference.project, None)?;
        let here = || {
            self.roster(project.machine)
                .identities
                .iter()
                .filter(|identity| identity.workspace == project.path)
        };
        here()
            .find(|identity| identity.handle == handle)
            .or_else(|| here().find(|identity| identity.former.iter().any(|had| had == handle)))
            .map(|identity| (project.machine, identity))
    }

    /// The board holding the card `text` names, `text` being a card
    /// reference as written in the project at `home`. Nothing for one naming
    /// no card.
    pub fn card_board(&self, home: ProjectId, text: &str, cx: &App) -> Option<&Entity<Board>> {
        let reference = reference::parse(text)?;
        let Target::Card { key, handle } = reference.target else {
            return None;
        };
        let held = self
            .named_project(reference.project, Some(home))?
            .keyed_board(key, cx)?;
        held.read(cx).card_at(handle).map(|_| held)
    }

    /// The boards holding the cards `card` waits on, `card` being on a board
    /// of the project at `home`.
    pub fn blocking_boards<'a>(
        &'a self,
        home: ProjectId,
        card: &'a artifact::board::Card,
        cx: &'a App,
    ) -> impl Iterator<Item = &'a Entity<Board>> {
        card.blocked_by
            .iter()
            .filter_map(move |blocker| self.card_board(home, blocker, cx))
    }

    /// The open projects' boards as this workspace holds them — what
    /// [`artifact::board::blocking`] finds the other end of a card's
    /// references through.
    pub fn shelf<'a>(&'a self, cx: &'a App) -> Held<'a> {
        Held {
            workspace: self,
            cx,
        }
    }

    /// The project `name` names, or with none the one at `home`, else the
    /// active one.
    fn named_project(&self, name: Option<&str>, home: Option<ProjectId>) -> Option<&Project> {
        match (name, home) {
            (Some(name), _) => self
                .projects
                .iter()
                .find(|project| reference::names(&project.path, name)),
            (None, Some(home)) => self.project(home),
            (None, None) => self.active_project(),
        }
    }
}

/// The card `key-handle` names in `project`, as a part of its board. `text`
/// is the reference, for the refusal.
fn card(
    project: &Project,
    key: &str,
    handle: u64,
    text: &str,
    cx: &App,
) -> Result<Resolved, String> {
    let Some(board) = project.keyed_board(key, cx).map(|held| held.read(cx)) else {
        return Err(Error::NotFound {
            what: "board",
            named: key.to_owned(),
        }
        .to_string());
    };
    let Some(found) = board.card_at(handle) else {
        return Err(Error::NotFound {
            what: "card",
            named: text.to_owned(),
        }
        .to_string());
    };
    let Some(number) = board.number else {
        return Err(format!("{text} is on a board with no number"));
    };
    Ok(Resolved {
        project: project.id,
        showing: Showing::Board(board.id.clone()),
        kind: Kind::Board,
        number: Number::project(number),
        part: Some(Part::Card(Card {
            id: found.id.clone(),
            handle: board
                .handle_of(found)
                .unwrap_or_else(|| format!("{key}-{handle}")),
            text: found.text.clone(),
        })),
        title: board.name.clone(),
    })
}

/// The blocks of `disk` a span of lines or a heading names. `text` is the
/// reference, for the refusal.
fn passage(disk: Rc<Disk>, within: Within<'_>, text: &str) -> Result<Passage, String> {
    let (bytes, heading) = anchor::excerpt(&disk.text, within, text).map_err(|e| e.to_string())?;
    let label = match (heading, within) {
        (Some(heading), _) => heading.text,
        (None, Within::Span(span)) if span.from == span.to => format!("line {span}"),
        (None, Within::Span(span)) => format!("lines {span}"),
        (None, Within::Heading(name)) => name.to_owned(),
        (None, Within::Sheet { .. }) => unreachable!("refused by `anchor::excerpt`"),
    };
    let first = disk
        .blocks
        .iter()
        .position(|block| !block.is_empty() && block.end > bytes.start);
    let last = disk
        .blocks
        .iter()
        .rposition(|block| !block.is_empty() && block.start < bytes.end);
    let (Some(first), Some(last)) = (first, last) else {
        return Err(format!("{text} names nothing in the article"));
    };
    Ok(Passage {
        blocks: first..last + 1,
        source: disk.blocks[first].start..disk.blocks[last].end,
        disk,
        label,
    })
}

/// [`Workspace::resolve`] on the installed workspace.
pub fn resolve_in(text: &str, cx: &App) -> Option<Resolved> {
    current(cx)?.read(cx).resolve(text, cx).ok()
}

/// The workspace [`Workspace::install`] made current.
pub fn current(cx: &App) -> Option<Entity<Workspace>> {
    cx.try_global::<Current>()?.0.upgrade()
}

#[cfg(test)]
#[path = "../../../tests/unit/references.rs"]
mod tests;

/// The open projects' boards in memory — see [`Workspace::shelf`].
pub struct Held<'a> {
    workspace: &'a Workspace,
    cx: &'a App,
}

impl Shelf for Held<'_> {
    fn project(&self, from: &Path, name: Option<&str>) -> Option<PathBuf> {
        let from = self.workspace.ids.find(Machine::Local, from)?;
        let project = self.workspace.named_project(name, Some(from))?;
        Some(project.path.clone())
    }

    fn card(&self, project: &Path, key: &str, handle: u64) -> Option<Found> {
        let project = self.workspace.ids.find(Machine::Local, project)?;
        let board = self
            .workspace
            .project(project)?
            .keyed_board(key, self.cx)?
            .read(self.cx);
        Some(Found {
            board: board.id.clone(),
            key: board.key.clone(),
            card: board.card_at(handle)?.id.clone(),
        })
    }
}
