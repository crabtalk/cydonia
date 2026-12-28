//! The workspace search: a query applied from the palette — see
//! [`crate::view::modals::palette`] — narrows the sidebar, the boards and the
//! panes' find bars until the sidebar's clear button is pressed.

use crate::{
    model::{host::Host, project::Machine, workspace::Workspace},
    view::{kit::entry_search::Hit, sidebar::Row},
};
use artifact::{kind::Kind, search::Query};
use bezel::gpui::{App, Context, Entity, Task};
use protocol::{
    project::{self, Found},
    projects,
};
use std::time::Duration;

/// How long typing has to pause before the query is searched.
pub(crate) const SETTLE: Duration = Duration::from_millis(80);

struct Applied {
    query: Query,
    filter: Option<Kind>,
    found: Vec<Found>,
    ready: bool,
}

/// The query applied to the workspace, while there is one. One entity for the
/// window: the sidebar draws its rows by it, and the window hands it to every
/// pane's find.
pub(crate) struct Search {
    workspace: Entity<Workspace>,
    applied: Option<Applied>,
    task: Option<Task<()>>,
    /// What is searched changed since the search under way was asked.
    again: bool,
    /// Every session's [`crate::model::session::ChatSession::said`], summed,
    /// when they were last searched.
    said: u64,
}

impl Search {
    pub(crate) fn new(workspace: Entity<Workspace>) -> Self {
        Self {
            workspace,
            applied: None,
            task: None,
            again: false,
            said: 0,
        }
    }

    /// What the palette opens holding: the applied query and its kind.
    pub(crate) fn draft(&self) -> (String, Option<Kind>) {
        self.applied
            .as_ref()
            .map_or_else(Default::default, |applied| {
                (applied.query.text().to_owned(), applied.filter)
            })
    }

    /// Apply `query`, narrowed to `kind`, to the workspace.
    pub(crate) fn apply(&mut self, query: Query, kind: Option<Kind>, cx: &mut Context<Self>) {
        self.applied = Some(Applied {
            query,
            filter: kind,
            found: Vec::new(),
            ready: false,
        });
        self.task = None;
        self.refresh(cx);
        cx.notify();
    }

    /// Search again where a turn has started or ended in a session since the
    /// sessions were last searched.
    pub(crate) fn follow_sessions(&mut self, cx: &mut Context<Self>) {
        if self.applied.is_some() && self.said(cx) != self.said {
            self.refresh(cx);
        }
    }

    fn said(&self, cx: &App) -> u64 {
        let workspace = self.workspace.read(cx);
        workspace.chats(cx).map(|chat| chat.said).sum()
    }

    /// Search the open projects for the applied query again, once the search
    /// under way has answered. Every session's file is read for one.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(applied) = self.applied.as_ref() else {
            return;
        };
        self.said = self.said(cx);
        if self.task.is_some() {
            self.again = true;
            return;
        }
        let query = applied.query.clone();
        self.task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SETTLE).await;
                let asked = this.update(cx, |this, cx| {
                    this.again = false;
                    ask(&query, cx)
                });
                let Ok(asked) = asked else { return };
                let found = asked.await;
                let again = this.update(cx, |this, cx| {
                    if let Some(applied) = this.applied.as_mut() {
                        applied.found = found;
                        applied.ready = true;
                    }
                    if !this.again {
                        this.task = None;
                    }
                    cx.notify();
                    this.again
                });
                if !again.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    pub(crate) fn query(&self) -> Option<&Query> {
        self.applied.as_ref().map(|a| &a.query)
    }

    /// The rows the applied query leaves standing, most relevant first.
    pub(crate) fn rows(&self, cx: &App) -> Option<Vec<Row>> {
        let applied = self.applied.as_ref()?;
        Some(
            Hit::ranked(applied.found.clone(), self.workspace.read(cx), cx)
                .into_iter()
                .filter(|hit| {
                    applied
                        .filter
                        .is_none_or(|kind| hit.row.kind() == Some(kind))
                })
                .map(|hit| hit.row)
                .collect(),
        )
    }

    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        self.applied = None;
        self.task = None;
        cx.notify();
    }

    /// The applied query as the sidebar shows it: its text, its kind, and
    /// whether its search has come back.
    pub(crate) fn shown(&self) -> Option<(String, Option<Kind>, bool)> {
        let applied = self.applied.as_ref()?;
        Some((
            applied.query.text().to_owned(),
            applied.filter,
            applied.ready,
        ))
    }
}

/// Every entry of the open projects holding `query`, as the runtime finds
/// them. Nothing where the runtime does not answer.
pub(crate) fn ask(query: &Query, cx: &mut App) -> impl Future<Output = Vec<Found>> + use<> {
    let text = query.text().to_owned();
    let answer = Host::ask(cx, Machine::Local, |ticket| projects::Request::search {
        query: text,
        ticket,
    });
    async move {
        match answer.await {
            Ok(project::Event::Found { found, .. }) => found,
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/workspace_search.rs"]
mod tests;
