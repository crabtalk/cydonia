//! The rows of the `@` picker and the previews for entry links.

use crate::{
    model::{
        project::ProjectId,
        workspace::{
            Workspace,
            references::{self, Part},
        },
    },
    view::{
        kit::{
            icon::{kind_icon, session_icon},
            stamp,
            text::{CardTitle, KindName as _, untitled},
        },
        sidebar::Row,
    },
};
use artifact::{
    board::{Board, Card},
    kind::Kind,
    reference::{self, Prefix, Reference, Target},
    session::number::Number,
};
use bezel::{
    gpui::{App, Global, SharedString},
    ui::{icons, icons::Icon},
};
use editor::{Mention, MentionInsertion};
use markdown::Preview;

/// Rows the menu lists at most.
pub(crate) const SHOWN: usize = 20;

/// The mark every `cydonia://` chip paints. Inline chips paint only a glyph's
/// SVG, in the text colour — a file icon paints nothing there.
const MARK: Icon = Icon::glyph(include_bytes!("../../../../assets/mark.svg"));

#[derive(Clone)]
pub(crate) struct Linkable {
    /// A session's agent's mark, else its kind's.
    pub(crate) icon: Icon,
    pub(crate) title: String,
    pub(crate) about: String,
    pub(crate) url: String,
    pub(crate) touched: u128,
    /// The directory name of the project it is in.
    pub(crate) project: String,
    /// In the active project, the one a bare `#12` means.
    pub(crate) active: bool,
    pub(crate) number: Number,
    /// A board's card prefix.
    pub(crate) key: Option<String>,
    /// A session's agent.
    pub(crate) agent: Option<String>,
    pub(crate) archived: bool,
    pub(crate) kind: Kind,
    /// Its labels — see [`artifact::label`].
    pub(crate) labels: Vec<String>,
    /// The sidebar's row for it.
    pub(crate) row: Row,
}

/// The entries `@` can link, most recently touched first. Rebuilt whenever
/// the workspace changes.
#[derive(Default)]
pub(crate) struct Linkables(pub(crate) Vec<Linkable>);

impl Global for Linkables {}

/// Every open project's entries, as what `@` lists. Installed with
/// `cx.set_global`.
pub(crate) fn read(workspace: &Workspace, cx: &App) -> Linkables {
    let active = workspace.active_project().map(|project| &project.path);
    let mut held = Vec::new();
    for project in &workspace.projects {
        let Some(name) = reference::project_name(&project.path) else {
            continue;
        };
        let active = active == Some(&project.path);
        held.extend(project.entries(cx).filter_map(|entry| {
            let number = entry.number?;
            let kind = entry.showing.kind();
            let url = number.reference(Some(&name), None).link();
            let shown = number
                .reference(Some(&name), None)
                .relative(active)
                .to_string();
            let icon = entry
                .client
                .as_deref()
                .map_or_else(|| kind_icon(kind), |agent| session_icon(agent, workspace));
            let about = match entry.client.as_ref().or(entry.board_key.as_ref()) {
                Some(detail) => format!("{} · {detail} · {shown}", kind.label()),
                None => format!("{} · {shown}", kind.label()),
            };
            Some(Linkable {
                icon,
                title: untitled(&entry.title, kind.untitled()),
                about,
                url,
                touched: entry.touched,
                project: name.to_string(),
                active,
                number,
                key: entry.board_key,
                agent: entry.client,
                archived: entry.archived,
                kind,
                labels: entry.labels,
                row: Row::Entry {
                    project: project.id,
                    showing: entry.showing,
                },
            })
        }));
    }
    held.sort_by_key(|linkable| std::cmp::Reverse(linkable.touched));
    Linkables(held)
}

/// The `@` source: the agents whose name or handle holds the query, the
/// active project's first, then every entry but the sessions and every card
/// in [`Query::rank_named`]'s order, the cards whose text holds the query
/// last. An agent's handle and `#` list its sessions instead — see
/// [`sessions`].
pub(crate) fn source(query: &str, cx: &App) -> Vec<Mention> {
    if let Some(sessions) = sessions(query, cx) {
        return sessions;
    }
    let mut rows = agents(query, cx);
    rows.extend(entries(query, cx));
    rows.truncate(SHOWN);
    rows
}

/// The sessions `query` starts a reference to, `crab#11` or `foo@crab#11`:
/// those of every agent with that handle, in every open project or the one
/// named. The number typed exactly leads, then the numbers starting with it,
/// then the titles holding it; within each the active project's first, then
/// the newest. An archived session is listed for its exact number alone.
/// Nothing where no agent has that handle.
fn sessions(query: &str, cx: &App) -> Option<Vec<Mention>> {
    let (agent, rest) = query.split_once('#')?;
    let (scope, handle) = match agent.rsplit_once('@') {
        Some((project, handle)) => (Some(project), handle),
        None => (None, agent),
    };
    let workspace = references::current(cx)?;
    let workspace = workspace.read(cx);
    let active = workspace.active_project().map(|project| project.id);
    let agents: Vec<_> = workspace
        .every_identity()
        .into_iter()
        .filter(|(_, identity)| identity.handle.eq_ignore_ascii_case(handle))
        .collect();
    if agents.is_empty() {
        return None;
    }
    let title = rest.to_lowercase();
    let mut found = Vec::new();
    for (machine, identity) in agents {
        for chat in workspace.identity_sessions(&identity.id, cx) {
            let Some(project) = workspace
                .project_of(chat.session)
                .map(|ix| &workspace.projects[ix])
                .filter(|project| project.machine == machine)
                .filter(|project| scope.is_none_or(|name| reference::names(&project.path, name)))
            else {
                continue;
            };
            let Some(number) = &chat.number else {
                continue;
            };
            let digits = match number.agent {
                Some(_) => number.n.to_string(),
                None => String::new(),
            };
            let place = if !rest.is_empty() && digits == rest {
                0
            } else if chat.closed {
                continue;
            } else if !rest.is_empty() && digits.starts_with(rest) {
                1
            } else if chat.label().to_lowercase().contains(&title) {
                2
            } else {
                continue;
            };
            let order = (
                place,
                active != Some(project.id),
                std::cmp::Reverse(chat.touched()),
            );
            found.push((order, identity, project, number, chat));
        }
    }
    found.sort_by_key(|(order, ..)| *order);
    Some(
        found
            .into_iter()
            .filter_map(|((_, inactive, _), identity, project, number, chat)| {
                let name = reference::project_name(&project.path)?;
                let named = number.reference(Some(&name), None);
                let url = named.link();
                Some(Mention {
                    icon: Some(kind_icon(Kind::Session)),
                    label: SharedString::from(chat.label()),
                    description: Some(SharedString::from(format!(
                        "{} · {} · {}",
                        identity.name,
                        named.relative(!inactive),
                        stamp::coarse(chat.touched())
                    ))),
                    insertion: MentionInsertion::Chip(url),
                })
            })
            .take(SHOWN)
            .collect(),
    )
}

/// The agents whose name or handle holds `query`, the active project's
/// first, each linked as `cydonia://foo@handle`.
fn agents(query: &str, cx: &App) -> Vec<Mention> {
    let Some(workspace) = references::current(cx) else {
        return Vec::new();
    };
    let workspace = workspace.read(cx);
    let active = workspace
        .active_project()
        .map(|project| (project.machine, &project.path));
    let query = query.to_lowercase();
    let mut held: Vec<_> = workspace
        .every_identity()
        .into_iter()
        .filter(|(_, identity)| {
            identity.name.to_lowercase().contains(&query) || identity.handle.contains(&query)
        })
        .collect();
    held.sort_by_key(|(machine, identity)| Some((*machine, &identity.workspace)) != active);
    held.into_iter()
        .filter_map(|(_, identity)| {
            let project = reference::project_name(&identity.workspace)?;
            let url = Reference {
                project: Some(&project),
                target: Target::Agent {
                    handle: &identity.handle,
                    session: None,
                },
            }
            .link();
            Some(Mention {
                icon: Some(icons::development::Bot.into()),
                label: SharedString::from(identity.name.clone()),
                description: Some(SharedString::from(format!(
                    "Agent · @{} · {project}",
                    identity.handle
                ))),
                insertion: MentionInsertion::Chip(url),
            })
        })
        .collect()
}

/// Every entry but the sessions and every card `query` names, in
/// [`Query::rank_named`]'s order, the cards whose text holds it last.
pub(crate) fn entries(query: &str, cx: &App) -> Vec<Mention> {
    let held = cx
        .try_global::<Linkables>()
        .map_or(&[][..], |Linkables(held)| held.as_slice());
    let workspace = references::current(cx);
    let cards = workspace
        .as_ref()
        .map(|workspace| carded(workspace.read(cx), cx))
        .unwrap_or_default();
    let (named, holding) = Query::parse(query).rank_named(held, &cards);
    named
        .into_iter()
        .filter(|named| match named {
            Named::Entry(ix) => held[*ix].kind != Kind::Session,
            Named::Card(_) => true,
        })
        .map(|named| match named {
            Named::Entry(ix) => {
                let linkable = &held[ix];
                Mention {
                    icon: Some(linkable.icon.clone()),
                    label: SharedString::from(linkable.title.clone()),
                    description: Some(SharedString::from(linkable.about.clone())),
                    insertion: MentionInsertion::Chip(linkable.url.clone()),
                }
            }
            Named::Card(ix) => card_mention(&cards[ix]),
        })
        .chain(holding.into_iter().map(|ix| card_mention(&cards[ix])))
        .take(SHOWN)
        .collect()
}

/// One row of [`Query::rank_named`]: a position in the entries or in the
/// cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Named {
    Entry(usize),
    Card(usize),
}

/// A card `@` can link: one with a handle, on a board with a key.
pub(crate) struct Carded<'a> {
    /// The directory name of the project it is in.
    pub(crate) project: String,
    /// The project it is in.
    pub(crate) home: ProjectId,
    /// In the active project, the one a bare `DEV-12` means.
    pub(crate) active: bool,
    pub(crate) board: &'a Board,
    pub(crate) card: &'a Card,
    /// The `12` in `DEV-12`.
    pub(crate) number: u64,
    /// `DEV-12`.
    pub(crate) handle: String,
}

/// Every open project's cards `@` can link, in board and column order.
/// Read per query rather than kept in [`Linkables`]: that is rebuilt on
/// every workspace change, and a project's cards run to hundreds.
impl Carded<'_> {
    /// `foo#DEV-12`.
    pub(crate) fn reference(&self) -> Reference<'_> {
        Reference {
            project: Some(&self.project),
            target: Target::Card {
                key: &self.board.key,
                handle: self.number,
            },
        }
    }
}

pub(crate) fn carded<'a>(workspace: &'a Workspace, cx: &'a App) -> Vec<Carded<'a>> {
    let active = workspace.active_project().map(|project| project.id);
    let mut cards = Vec::new();
    for project in &workspace.projects {
        let Some(name) = reference::project_name(&project.path) else {
            continue;
        };
        for board in project.boards.iter().map(|held| held.board.read(cx)) {
            for card in board.columns.iter().flat_map(|column| &column.cards) {
                let (Some(number), Some(handle)) = (card.handle, board.handle_of(card)) else {
                    continue;
                };
                cards.push(Carded {
                    project: name.to_string(),
                    home: project.id,
                    active: active == Some(project.id),
                    board,
                    card,
                    number,
                    handle,
                });
            }
        }
    }
    cards
}

/// What `@` or the search palette is asked for: a kind's prefix, `s:`, `a:` or
/// `b:` in either case, then a label's, `l:` and the label, then the rest.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Query<'a> {
    pub(crate) kind: Option<Kind>,
    pub(crate) label: Option<String>,
    pub(crate) rest: &'a str,
}

impl<'a> Query<'a> {
    pub(crate) fn parse(query: &'a str) -> Self {
        let (kind, query) = Self::kind_prefix(query);
        let (label, rest) = Self::label_prefix(query);
        Self { kind, label, rest }
    }

    /// The kind a query opens with, `s:`, `a:` or `b:` in either case, and the
    /// query after it.
    fn kind_prefix(query: &'a str) -> (Option<Kind>, &'a str) {
        let query = query.trim_start();
        let kind = match query.get(..2).map(str::to_ascii_lowercase).as_deref() {
            Some("s:") => Kind::Session,
            Some("a:") => Kind::Article,
            Some("b:") => Kind::Board,
            _ => return (None, query),
        };
        (Some(kind), &query[2..])
    }

    /// The label a query opens with, `l:` in either case and the word after it,
    /// normalised, and the query after it.
    fn label_prefix(query: &'a str) -> (Option<String>, &'a str) {
        let query = query.trim_start();
        if query.get(..2).map(str::to_ascii_lowercase).as_deref() != Some("l:") {
            return (None, query);
        }
        let rest = &query[2..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        match artifact::label::normalize(&rest[..end]) {
            Some(label) => (Some(label), &rest[end..]),
            None => (None, query),
        }
    }

    /// What `query` lists, as positions in `held`, best first. An empty query
    /// lists the active project, archived entries last. A query opening with a
    /// kind's prefix — `s:`, `a:` or `b:` — lists that kind alone, and one
    /// naming a label — `l:` and the label — the entries carrying it alone. A
    /// label with nothing after it lists every entry carrying it.
    ///
    /// Each entry is placed by its best match: an exact reference — see
    /// [`Query::references`] — then a title starting with the query, then a reference
    /// prefix or a title holding it, then a session's agent holding it. A
    /// label is matched as a title is, against the query as a label — see
    /// [`artifact::label::normalize`]. Titles and labels are matched in every
    /// project, and not for a query holding `#`. Archived
    /// entries follow every other match but an exact reference. Within a place
    /// the active project leads; ties keep the most recently touched first.
    pub(crate) fn rank(&self, held: &[Linkable]) -> Vec<usize> {
        let mut rows = match (&self.label, self.rest.trim().is_empty()) {
            (Some(_), true) => {
                let mut rows: Vec<usize> = (0..held.len()).collect();
                rows.sort_by_key(|&ix| held[ix].archived);
                rows
            }
            _ => self.rank_all(held),
        };
        if let Some(kind) = self.kind {
            rows.retain(|&ix| held[ix].kind == kind);
        }
        if let Some(label) = &self.label {
            rows.retain(|&ix| held[ix].labels.contains(label));
        }
        rows
    }

    /// The cards the query names: by handle, best first, then the cards whose
    /// text holds it. A bare number, with no `#`, names the active project's
    /// cards of that handle on every board. Nothing for a query with a kind or
    /// label prefix.
    pub(crate) fn rank_cards(&self, cards: &[Carded]) -> (Vec<usize>, Vec<usize>) {
        let query = self.rest.trim();
        if self.kind.is_some() || self.label.is_some() || query.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut named: Vec<(bool, u64, usize)> = Vec::new();
        if let Some(reference::Partial {
            project: None,
            target: Prefix::Number(handle),
        }) = reference::partial(query)
            && !query.contains('#')
        {
            named.extend(cards.iter().enumerate().filter_map(|(ix, carded)| {
                let number = carded.card.handle?;
                (carded.active && number.to_string() == handle).then_some((false, number, ix))
            }));
        }
        if let Some(reference::Partial {
            project,
            target: Prefix::Card { key, handle },
        }) = reference::partial(query)
        {
            for (ix, carded) in cards.iter().enumerate() {
                let scoped = match project {
                    None => carded.active,
                    Some(name) => carded.project.eq_ignore_ascii_case(name),
                };
                let Some(number) = carded.card.handle else {
                    continue;
                };
                let digits = number.to_string();
                if scoped
                    && carded.board.key.eq_ignore_ascii_case(key)
                    && digits.starts_with(handle)
                {
                    named.push((digits != handle, number, ix));
                }
            }
        }
        named.sort_by_key(|&(inexact, number, _)| (inexact, number));
        let named: Vec<usize> = named.into_iter().map(|(.., ix)| ix).collect();
        if query.contains('#') {
            return (named, Vec::new());
        }
        let lower = query.to_lowercase();
        let mut holding: Vec<usize> = (0..cards.len())
            .filter(|ix| !named.contains(ix))
            .filter(|&ix| cards[ix].card.text.to_lowercase().contains(&lower))
            .collect();
        holding.sort_by_key(|&ix| (cards[ix].board.archived, !cards[ix].active));
        (named, holding)
    }

    /// What the query names of `held` and `cards`, best first: the entries an
    /// exact reference names, then the cards a handle names — see
    /// [`Query::rank_cards`] — then the rest of [`Query::rank`]. Apart, the
    /// cards whose text holds the query.
    pub(crate) fn rank_named(
        &self,
        held: &[Linkable],
        cards: &[Carded],
    ) -> (Vec<Named>, Vec<usize>) {
        let (named, holding) = self.rank_cards(cards);
        let query = self.rest.trim();
        let exact = Self::references(query, held);
        let (lead, rest): (Vec<usize>, Vec<usize>) = self
            .rank(held)
            .into_iter()
            .partition(|ix| exact.contains(ix) && held[*ix].named_by(query));
        let rows = lead
            .into_iter()
            .map(Named::Entry)
            .chain(named.into_iter().map(Named::Card))
            .chain(rest.into_iter().map(Named::Entry))
            .collect();
        (rows, holding)
    }

    fn rank_all(&self, held: &[Linkable]) -> Vec<usize> {
        let query = self.rest.trim();
        if query.is_empty() {
            let mut rows: Vec<usize> = (0..held.len()).filter(|&ix| held[ix].active).collect();
            rows.sort_by_key(|&ix| held[ix].archived);
            return rows;
        }
        let mut place: Vec<Option<u8>> = vec![None; held.len()];
        for ix in Self::references(query, held) {
            place[ix] = Some(match held[ix].named_by(query) {
                true => 0,
                false => 2,
            });
        }
        if !query.contains('#') {
            let lower = query.to_lowercase();
            let label = artifact::label::normalize(query).unwrap_or_default();
            for (ix, linkable) in held.iter().enumerate() {
                let title = linkable.title.to_lowercase();
                let labels = || linkable.labels.iter();
                let found =
                    if title.starts_with(&lower) || labels().any(|held| held.starts_with(&label)) {
                        Some(1)
                    } else if title.contains(&lower) || labels().any(|held| held.contains(&label)) {
                        Some(2)
                    } else if linkable
                        .agent
                        .as_ref()
                        .is_some_and(|agent| agent.to_lowercase().contains(&lower))
                    {
                        Some(3)
                    } else {
                        None
                    };
                place[ix] = match (place[ix], found) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
        }
        let mut rows: Vec<(bool, u8, bool, usize)> = place
            .into_iter()
            .enumerate()
            .filter_map(|(ix, place)| {
                let place = place?;
                let sunk = place > 0 && held[ix].archived;
                Some((sunk, place, !held[ix].active, ix))
            })
            .collect();
        rows.sort_by_key(|&(sunk, place, inactive, _)| (sunk, place, inactive));
        rows.into_iter().map(|(.., ix)| ix).collect()
    }

    /// The entries `query` starts a reference to, as positions in `held`, best
    /// first. Nothing for an empty query.
    ///
    /// Read as [`reference::partial`]: a number prefix lists the entries whose
    /// number starts with it, a key prefix the boards whose key does, each in the
    /// project named before the `#` or the active one. An exact number or key
    /// leads; ties keep the most recently touched first.
    fn references(query: &str, held: &[Linkable]) -> Vec<usize> {
        let query = query.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let Some(partial) = reference::partial(query) else {
            return Vec::new();
        };
        let scoped: Vec<usize> = (0..held.len())
            .filter(|&ix| match partial.project {
                None => held[ix].active,
                Some(name) => held[ix].project.eq_ignore_ascii_case(name),
            })
            .collect();
        match partial.target {
            Prefix::Number(number) => Self::by_prefix(&scoped, number, held, |linkable| {
                (linkable.number.agent.is_none()).then(|| linkable.number.n.to_string())
            }),
            Prefix::Key(key) => Self::by_prefix(&scoped, key, held, |linkable| {
                linkable.key.as_ref().map(|key| key.to_lowercase())
            }),
            Prefix::Card { .. } => Vec::new(),
        }
    }

    /// The positions in `scoped` whose `field` starts with `prefix`, compared
    /// lowercase, the exact one first.
    fn by_prefix(
        scoped: &[usize],
        prefix: &str,
        held: &[Linkable],
        field: impl Fn(&Linkable) -> Option<String>,
    ) -> Vec<usize> {
        let prefix = prefix.to_lowercase();
        let mut rows: Vec<(bool, usize)> = scoped
            .iter()
            .filter_map(|&ix| {
                let value = field(&held[ix])?;
                value.starts_with(&prefix).then_some((value != prefix, ix))
            })
            .collect();
        rows.sort_by_key(|&(inexact, _)| inexact);
        rows.into_iter().map(|(_, ix)| ix).collect()
    }
}

impl Linkable {
    /// Whether `query` names this entry exactly: its number or its key.
    fn named_by(&self, query: &str) -> bool {
        let target = query.rsplit_once('#').map_or(query, |(_, rest)| rest);
        (self.number.agent.is_none() && target == self.number.n.to_string())
            || self
                .key
                .as_ref()
                .is_some_and(|key| key.eq_ignore_ascii_case(target))
    }
}

fn card_mention(carded: &Carded) -> Mention {
    let shown = carded.reference().relative(carded.active).to_string();
    Mention {
        icon: Some(kind_icon(Kind::Board)),
        label: SharedString::from(shown),
        description: Some(SharedString::from(format!(
            "{} · {}",
            carded.card.short_title(),
            untitled(&carded.board.name, Kind::Board.untitled())
        ))),
        insertion: MentionInsertion::Chip(carded.reference().link()),
    }
}

/// What a chip linking an entry paints: its title, and its kind's mark. A
/// run of a session's turns adds the run, and part of an article the lines or
/// the heading. A card paints its title — see [`card_chip_title`] — and handle. An agent paints its
/// name. A link naming no entry paints the reference and the app's mark.
pub(crate) fn preview(url: &str, cx: &App) -> Option<Preview> {
    let reference = url.strip_prefix(crate::view::kit::link::SCHEME)?;
    let agent = crate::model::workspace::references::current(cx)
        .and_then(|workspace| Some(workspace.read(cx).agent_named(reference)?.1.name.clone()));
    if let Some(name) = agent {
        return Some(Preview {
            title: Some(SharedString::from(name)),
            glyph: Some(MARK),
            ..Preview::default()
        });
    }
    let Some(resolved) = crate::model::workspace::references::resolve_in(reference, cx) else {
        return Some(Preview {
            title: Some(SharedString::from(reference.to_owned())),
            glyph: Some(MARK),
            ..Preview::default()
        });
    };
    let title = untitled(&resolved.title, resolved.kind.untitled());
    let title = match resolved.part {
        Some(Part::Turns(turns)) if turns.from == turns.to => format!("{title} · turn {turns}"),
        Some(Part::Turns(turns)) => format!("{title} · turns {turns}"),
        Some(Part::Passage(passage)) => format!("{title} · {}", passage.label),
        Some(Part::Sheet(sheet)) => match sheet.range {
            Some(range) => format!("{title} · {}!{range}", sheet.name),
            None => format!("{title} · {}", sheet.name),
        },
        Some(Part::Card(card)) => format!(
            "{} · {}",
            markdown::parse(&card.text).chip_title(),
            card.handle
        ),
        None => title,
    };
    Some(Preview {
        title: Some(title.into()),
        glyph: Some(MARK),
        ..Preview::default()
    })
}

#[cfg(test)]
#[path = "../../../../tests/unit/mention_rank.rs"]
mod rank_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/mention_cards.rs"]
mod card_tests;
