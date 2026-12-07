//! What the sidebar lists, and in what order: read off the workspace and the
//! applied search. The sidebar draws it, and the window steps through it and
//! lands on it.

use super::{Group, Heading, Place, Row, shown};
use crate::{
    model::{
        host::Host,
        project::Machine,
        state,
        workspace::{Showing, Workspace},
    },
    view::search::Search,
};
use artifact::kind::Kind;
use bezel::gpui::{App, Entity};
use cupola::client::host::HostId;
use std::collections::HashMap;

/// One entry of a project, with what the list can be ordered by.
pub(super) struct Ranked {
    pub(super) archived: bool,
    touched: u128,
    /// Case-folded, for the comparison alone — the row draws its own name.
    name: String,
    pub(super) row: Row,
}

/// The sidebar's list as the workspace and the applied search have it.
pub(crate) struct List<'a> {
    workspace: &'a Workspace,
    search: &'a Search,
    cx: &'a App,
}

impl<'a> List<'a> {
    /// The list `workspace` holds, under the search `search` has applied.
    pub(crate) fn new(workspace: &Entity<Workspace>, search: &Entity<Search>, cx: &'a App) -> Self {
        Self {
            workspace: workspace.read(cx),
            search: search.read(cx),
            cx,
        }
    }

    /// Entries ordered by last user submission for sessions, last edit otherwise.
    ///
    /// One list rather than four: the kinds are told apart by their marks, and
    /// grouping by kind buries the table you are working in under every article
    /// you are not.
    pub(crate) fn entries(&self, project: usize) -> Vec<Row> {
        let features = &self.workspace.settings.features;
        let mut entries = self.ranked(project);
        // A project is read off disk whole whatever is switched on, so what a
        // switch hides it hides here — the entries stay in the project and in
        // memory, and turning it back on lists them again with nothing to
        // rescan.
        // What is archived is the library's to list.
        entries.retain(|entry| {
            !entry.archived
                && shown(&entry.row, features)
                && !self.filtered_out(&entry.row)
                && !self.claimed(&entry.row)
        });
        self.ungrouped(entries.into_iter().map(|entry| entry.row).collect())
    }

    /// Every one of a project's entries in the order the sidebar lists them,
    /// before anything is hidden or folded away.
    ///
    /// What a drag rewrites, which is why it is this list and not the one on
    /// screen: a kind switched off and an entry held by a space are both
    /// still in the project, and both keep the place they were put.
    pub(super) fn ranked(&self, project: usize) -> Vec<Ranked> {
        let (workspace, cx) = (self.workspace, self.cx);
        let Some(open) = workspace.projects.get(project) else {
            return Vec::new();
        };
        // Folded for the comparison and kept that way: a sort reads it many
        // times and the case is never shown from here.
        let folded = |name: &str| name.to_lowercase();
        let row = |showing| Row::Entry {
            project: open.id,
            showing,
        };
        // Apps are listed under their own heading — see [`Self::apps`].
        let mut entries: Vec<Ranked> = Kind::ALL
            .into_iter()
            .filter(|kind| *kind != Kind::App)
            .flat_map(|kind| open.every(kind, cx))
            // An article's thread is reached from its article.
            .filter(|facts| match facts.showing {
                crate::model::workspace::Showing::Session(id) => open
                    .session(id.id, cx)
                    .is_none_or(|chat| chat.article.is_none()),
                _ => true,
            })
            .map(|facts| Ranked {
                archived: facts.archived,
                touched: facts.touched,
                name: folded(&facts.label),
                row: row(facts.showing),
            })
            .collect();
        let sort = workspace.sort_of(project);
        // Archived entries sink and pinned ones rise, whatever the list is
        // ordered by: what is put away is out of the way, and a pin is a place
        // somebody asked for. The sort is what happens between them.
        let head = |entry: &Ranked| {
            let pin = entry
                .row
                .showing()
                .and_then(|showing| workspace.pin_rank(project, showing.clone(), cx));
            (entry.archived, pin.is_none(), pin.unwrap_or_default())
        };
        entries.sort_by(|a, b| {
            head(a).cmp(&head(b)).then_with(|| match sort {
                state::Sort::Name => a.name.cmp(&b.name),
                state::Sort::Touched => b.touched.cmp(&a.touched),
                // The arrangement, or the entry's stamp where there is none to
                // follow — an entry made since the order was written has no
                // rank yet, and is listed above the rows that do rather than
                // under them. So a new session arrives at the top of the
                // unpinned rows without displacing a pin.
                state::Sort::Manual => {
                    let rank = |entry: &Ranked| {
                        let at = entry
                            .row
                            .showing()
                            .and_then(|showing| workspace.rank_of(project, showing.clone(), cx));
                        (at.is_some(), at.unwrap_or_default())
                    };
                    rank(a)
                        .cmp(&rank(b))
                        .then_with(|| b.touched.cmp(&a.touched))
                }
            })
        });
        entries
    }

    /// Whether `row` is a session filed as an agent identity: reached through
    /// the identity's row, listed under it only in a search, and nowhere in
    /// the sidebar once the identity is gone.
    fn claimed(&self, row: &Row) -> bool {
        let Some(Showing::Session(id)) = row.showing() else {
            return false;
        };
        self.workspace
            .session(*id, self.cx)
            .is_some_and(|chat| chat.identity.is_some())
    }

    /// The sessions filed as the identity `id` and still in use, across the
    /// open projects, most recently touched first.
    fn agent_rows(&self, id: &str) -> Vec<Row> {
        let (workspace, cx) = (self.workspace, self.cx);
        if !workspace.settings.features.sessions {
            return Vec::new();
        }
        let mut sessions: Vec<(u128, Row)> = workspace
            .projects
            .iter()
            .flat_map(|open| {
                open.every(Kind::Session, cx)
                    .filter(|facts| match facts.showing {
                        Showing::Session(session) => open
                            .session(session.id, cx)
                            .is_some_and(|chat| chat.identity.as_deref() == Some(id)),
                        _ => false,
                    })
                    .filter(|facts| !facts.archived)
                    .map(|facts| {
                        let row = Row::Entry {
                            project: open.id,
                            showing: facts.showing,
                        };
                        (facts.touched, row)
                    })
            })
            .collect();
        sessions.sort_by_key(|(touched, _)| std::cmp::Reverse(*touched));
        let rows = sessions.into_iter().map(|(_, row)| row).collect();
        self.ungrouped(rows)
    }

    /// The apps listed, by name, for the Apps heading.
    fn apps(&self) -> Vec<Row> {
        let mut apps: Vec<(String, Row)> = self
            .workspace
            .listed_apps(self.cx)
            .map(|held| {
                (
                    held.program.read(self.cx).label().to_lowercase(),
                    Row::App(held.id.clone()),
                )
            })
            .collect();
        apps.sort_by(|a, b| a.0.cmp(&b.0));
        apps.into_iter().map(|(_, row)| row).collect()
    }

    /// Drop the rows a space holds while the spaces are listed: they are
    /// listed under it instead, and an entry is in one space at a time — see
    /// [`Workspace::arrange`] — so this is a tree and not a second copy of the
    /// list.
    fn ungrouped(&self, rows: Vec<Row>) -> Vec<Row> {
        let workspace = self.workspace;
        if !self.lists_spaces() {
            return rows;
        }
        rows.into_iter()
            .filter(|row| {
                row.member(workspace, self.cx)
                    .and_then(|member| workspace.space_holding(&member))
                    .is_none()
            })
            .collect()
    }

    /// The rows listed under a group while it is open: a project's own
    /// entries, or the ones a space arranges.
    ///
    /// A space's are in the order the arrangement lays the panes out, so the
    /// list reads across the window — and only what the space is the holder
    /// of. One entry is in one space at a time — see [`Workspace::arrange`] —
    /// and the same answer decides both lists, so a file written before that
    /// held lists its entry once here rather than twice, and never beside the
    /// copy [`Self::ungrouped`] took out of the project.
    fn members(&self, group: &Group) -> Vec<Row> {
        match group {
            Group::Project(path) => self
                .workspace
                .project_ix(*path)
                .map(|ix| self.entries(ix))
                .unwrap_or_default(),
            Group::Space(id) => self
                .space_rows(id)
                .into_iter()
                .filter(|row| !self.filtered_out(row))
                .collect(),
            Group::Team(id) => self
                .workspace
                .team_identities(id)
                .into_iter()
                .flat_map(|identity| {
                    let mut rows = vec![Row::Agent(Machine::Local, identity.id.clone())];
                    rows.extend(self.open_sessions(&identity.id));
                    rows
                })
                .collect(),
        }
    }

    /// The heads of the Agents section: the identities in no team, then a
    /// row per team. In a search, every identity, with no teams: what a search
    /// finds is listed under its identity.
    fn agent_heads(&self) -> Vec<Row> {
        let workspace = self.workspace;
        let teamless = workspace
            .teamless_identities()
            .into_iter()
            .map(|identity| Row::Agent(Machine::Local, identity.id.clone()));
        match self.search.query().is_some() {
            true => teamless
                .chain(workspace.teams().iter().flat_map(|team| {
                    workspace
                        .team_identities(&team.id)
                        .into_iter()
                        .map(|identity| Row::Agent(Machine::Local, identity.id.clone()))
                }))
                .collect(),
            false => teamless
                .chain(
                    workspace
                        .teams()
                        .iter()
                        .map(|team| Row::Group(Group::Team(team.id.clone()))),
                )
                .collect(),
        }
    }

    /// The identity's sessions while the sidebar lists them under it.
    fn open_sessions(&self, id: &str) -> Vec<Row> {
        match self.workspace.agent_open(id) {
            true => self.agent_rows(id),
            false => Vec::new(),
        }
    }

    /// The rows a space holds, before any project's label filter.
    fn space_rows(&self, id: &str) -> Vec<Row> {
        let workspace = self.workspace;
        let Some(ix) = workspace.space_ix(id) else {
            return Vec::new();
        };
        let space = &workspace.spaces[ix];
        workspace
            .listed_members(space)
            .iter()
            .filter(|member| workspace.space_holding(member) == Some(ix))
            .filter_map(|member| Row::of_member(member, workspace, self.cx))
            .collect()
    }

    /// Whether the spaces have a section of their own: switched on, and
    /// there being one.
    fn lists_spaces(&self) -> bool {
        let workspace = self.workspace;
        workspace.settings.appearance.spaces_in_sidebar && !workspace.spaces.is_empty()
    }

    /// Whether `row` is an entry its project's label filter leaves out.
    fn filtered_out(&self, row: &Row) -> bool {
        let Row::Entry { project, showing } = row else {
            return false;
        };
        let workspace = self.workspace;
        let Some(at) = workspace.project_ix(*project) else {
            return false;
        };
        let Some(label) = &workspace.projects[at].label else {
            return false;
        };
        !workspace
            .labels_of(at, showing, self.cx)
            .is_some_and(|labels| labels.contains(label))
    }

    /// Whether a filter hides rows from the order this row would be dragged in.
    pub(super) fn narrowed(&self, row: &Row) -> bool {
        if matches!(row, Row::Agent(..)) {
            return self.search.query().is_some();
        }
        let Row::Entry { project, .. } = row else {
            return false;
        };
        let workspace = self.workspace;
        workspace
            .project_ix(*project)
            .is_some_and(|at| workspace.projects[at].label.is_some())
    }

    /// Whether every row a space holds is left out by a label filter.
    fn emptied(&self, group: &Group) -> bool {
        let Group::Space(id) = group else {
            return false;
        };
        let rows = self.space_rows(id);
        !rows.is_empty() && rows.iter().all(|row| self.filtered_out(row))
    }

    /// Whether a group's rows are folded away under it.
    pub(crate) fn folded(&self, group: &Group) -> bool {
        let workspace = self.workspace;
        match group {
            Group::Project(path) => workspace
                .project_ix(*path)
                .is_some_and(|ix| !workspace.projects[ix].expanded),
            Group::Space(id) => workspace.space_folded(id),
            Group::Team(id) => workspace.team_folded(id),
        }
    }

    /// How far in a row is drawn: one step for a project's or an open
    /// space's rows when that is switched on.
    ///
    /// The indent is the whole of what says a row belongs to the heading above
    /// it. Nothing else is drawn on it — a rule beside it or a wash behind it
    /// is a second way of saying what the offset already says.
    pub(super) fn indent_of(&self, row: &Row) -> u8 {
        match row {
            // A space is not inside a project — it can hold panes from
            // several — so its row starts at the column's edge, where the
            // project headings are.
            Row::Group(Group::Space(_) | Group::Team(_))
            | Row::Agent(..)
            | Row::Heading(_)
            | Row::App(_) => 0,
            _ => u8::from(self.workspace.indent_project_rows),
        }
    }

    /// The heads listed under saved machine `id`: its open projects, then
    /// the agent identities it keeps.
    fn heads_of(&self, id: HostId) -> Vec<Row> {
        let workspace = self.workspace;
        let machine = Machine::Saved(id);
        let mut heads: Vec<Row> = workspace
            .projects
            .iter()
            .filter(|open| open.machine == machine)
            .map(|open| Row::Group(Group::Project(open.id)))
            .collect();
        if workspace.settings.features.sessions {
            heads.extend(
                Host::identities(self.cx, id)
                    .iter()
                    .map(|identity| Row::Agent(machine, identity.id.clone())),
            );
        }
        heads
    }

    /// Each head with its members the search that `matches` holds finds, left
    /// out where it has none. An agent's sessions the search finds are listed
    /// under it.
    fn matched(&self, heads: Vec<Row>, matches: &[Row], rows: &mut Vec<Row>) {
        let workspace = self.workspace;
        for head in heads {
            let members = match &head {
                Row::Group(Group::Project(path)) => self.ungrouped(
                    workspace
                        .project_ix(*path)
                        .map(|ix| self.ranked(ix))
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|e| !e.archived)
                        .map(|e| e.row)
                        .collect(),
                ),
                Row::Group(group) => self.members(group),
                Row::Agent(_, id) => self.agent_rows(id),
                _ => Vec::new(),
            };
            let agent = matches!(head, Row::Agent(..));
            let members: Vec<_> = members
                .into_iter()
                .filter(|row| {
                    matches.contains(row)
                        && !self.filtered_out(row)
                        && (agent || !self.claimed(row))
                })
                .collect();
            if !members.is_empty() {
                rows.push(head);
                rows.extend(members);
            }
        }
    }

    /// Each head, its members after it while it is open.
    fn unfolded(&self, heads: Vec<Row>, rows: &mut Vec<Row>) {
        for head in heads {
            let Row::Group(group) = &head else {
                let sessions = match &head {
                    Row::Agent(_, id) => self.open_sessions(id),
                    _ => Vec::new(),
                };
                rows.push(head);
                rows.extend(sessions);
                continue;
            };
            if self.emptied(group) {
                continue;
            }
            let members = (!self.folded(group)).then(|| self.members(group));
            rows.push(head);
            rows.extend(members.into_iter().flatten());
        }
    }

    /// The machines saved, each with what [`Self::heads_of`] lists under it.
    fn machines(&self) -> Vec<(Row, Vec<Row>)> {
        #[cfg(unix)]
        if let Some(machines) = crate::model::machines::of(self.cx) {
            return machines
                .read(self.cx)
                .listed()
                .into_iter()
                .map(|machine| (Row::Machine(machine.id), self.heads_of(machine.id)))
                .collect();
        }
        Vec::new()
    }

    /// Every line the sidebar shows, in order. Addresses only: a project with a
    /// thousand articles costs a thousand `Row`s here and reads a title for
    /// none of them.
    pub(crate) fn rows(&self) -> Vec<Row> {
        let workspace = self.workspace;
        let projects = workspace
            .projects
            .iter()
            .filter(|open| open.machine == Machine::Local)
            .map(|open| Row::Group(Group::Project(open.id)));
        let spaces = workspace
            .space_tabs()
            .map(|space| Row::Group(Group::Space(space.to_owned())));
        // The projects' heading whether or not any are open: it holds the way
        // to open one. After the projects, the spaces, because a space is not
        // inside one.
        let mut sections = vec![(Heading::Projects, projects.collect::<Vec<_>>())];
        // The agents' heading whether or not there is one: it holds the way to
        // make one.
        if workspace.settings.features.sessions {
            sections.push((Heading::Agents, self.agent_heads()));
        }
        if self.lists_spaces() {
            sections.push((Heading::Spaces, spaces.collect()));
        }
        let apps = self.apps();
        let mut rows = Vec::new();
        if let Some(matches) = self.search.rows(self.cx) {
            for (heading, heads) in sections {
                let start = rows.len();
                rows.push(Row::Heading(heading));
                self.matched(heads, &matches, &mut rows);
                if rows.len() == start + 1 {
                    rows.pop();
                }
            }
            let apps: Vec<Row> = apps
                .into_iter()
                .filter(|row| matches.contains(row))
                .collect();
            if !apps.is_empty() {
                rows.push(Row::Heading(Heading::Apps));
                rows.extend(apps);
            }
            let start = rows.len();
            rows.push(Row::Heading(Heading::Machines));
            for (machine, groups) in self.machines() {
                let at = rows.len();
                rows.push(machine);
                self.matched(groups, &matches, &mut rows);
                if rows.len() == at + 1 {
                    rows.pop();
                }
            }
            if rows.len() == start + 1 {
                rows.pop();
            }
            return rows;
        }
        for (heading, heads) in sections {
            rows.push(Row::Heading(heading));
            if workspace.section_folded(heading.key()) {
                continue;
            }
            self.unfolded(heads, &mut rows);
        }
        if !apps.is_empty() {
            rows.push(Row::Heading(Heading::Apps));
            if !workspace.section_folded(Heading::Apps.key()) {
                rows.extend(apps);
            }
        }
        // The machines' heading whether or not one is saved: it holds the way
        // to add one.
        #[cfg(unix)]
        if crate::model::machines::of(self.cx).is_some() {
            rows.push(Row::Heading(Heading::Machines));
            if !workspace.section_folded(Heading::Machines.key()) {
                for (machine, groups) in self.machines() {
                    rows.push(machine);
                    self.unfolded(groups, &mut rows);
                }
            }
        }
        rows
    }

    /// Every open project's entries still in use, most recently touched first,
    /// with what a switch hides left out.
    pub(crate) fn recent_rows(&self) -> Vec<Row> {
        let features = &self.workspace.settings.features;
        let mut entries: Vec<Ranked> = (0..self.workspace.projects.len())
            .flat_map(|project| self.ranked(project))
            .filter(|entry| !entry.archived && shown(&entry.row, features))
            .collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.touched));
        entries.into_iter().map(|entry| entry.row).collect()
    }

    /// Where each row sits. Entries stay within the region of their project
    /// they are listed in — the pins, the rest, the archive — and a space's
    /// within that space.
    pub(super) fn row_places(&self, rows: &[Row]) -> HashMap<Row, Place> {
        let mut under: Option<&Row> = None;
        let mut section = Heading::Projects;
        rows.iter()
            .enumerate()
            .map(|(ix, row)| {
                let section_above = (ix != 0).then_some(section);
                let kind = match row {
                    Row::Heading(heading) => {
                        section = *heading;
                        under = None;
                        "heading".into()
                    }
                    Row::Group(Group::Project(project)) => {
                        match self.workspace.project(*project).map(|open| open.machine) {
                            Some(Machine::Saved(id)) => format!("projects-{id}").into(),
                            _ => "projects".into(),
                        }
                    }
                    Row::Group(Group::Space(_)) => "spaces".into(),
                    Row::Group(Group::Team(_)) => "teams".into(),
                    Row::Agent(Machine::Local, _) => "agents".into(),
                    Row::Agent(Machine::Saved(id), _) => format!("agents-{id}").into(),
                    Row::App(_) => "apps".into(),
                    Row::Machine(_) => "machines".into(),
                    Row::Entry { project, .. } => match under {
                        Some(Row::Group(Group::Space(id))) => format!("space-{id}").into(),
                        Some(Row::Agent(_, id)) => format!("agent-{id}").into(),
                        _ => format!(
                            "entries-{}-{}",
                            project,
                            row.pinned(self.workspace, self.cx),
                        )
                        .into(),
                    },
                };
                if matches!(row, Row::Group(_) | Row::Agent(..)) {
                    under = Some(row);
                }
                (
                    row.clone(),
                    Place {
                        kind,
                        section,
                        section_above,
                    },
                )
            })
            .collect()
    }
}
