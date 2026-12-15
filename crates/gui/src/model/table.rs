use crate::model::host::Host;
use artifact::table::{
    Home, Table as Record,
    rows::{Edit, Page, Revision},
};
use bezel::gpui::{App, Context};
use futures::channel::oneshot;
use protocol::{
    table::{Answer, Event, Sort, Write},
    tables::Handler as _,
};
use serde_json::Value;
use std::{collections::VecDeque, path::PathBuf};

pub const PAGE: i64 = 200;
const COLUMN: &str = "Column";

/// Where the answer to a queued write goes.
pub type Reply = oneshot::Sender<Result<Answer, String>>;

/// A table of a project as the window holds it: its record and its rows read
/// so far, from the first, as one page read at one revision. More rows are
/// asked for [`PAGE`] at a time, as the whole window again; the window is
/// asked again when the record is adopted or the sort changes. The window's
/// writes to the table are asked one at a time, in the order they were
/// queued.
pub struct Table {
    pub record: Record,
    /// The project's path, as the runtime's `tables` calls name it.
    pub project: PathBuf,
    pub sort: Option<Sort>,
    /// The rows read, from the first.
    window: Option<Page>,
    /// How many rows the window asks for.
    limit: i64,
    /// The read last asked and not yet answered, by the number it was given.
    asked: Option<u64>,
    next: u64,
    /// The writes queued and not yet asked.
    writes: VecDeque<(Write, Reply)>,
    /// Whether a write is asked and not yet answered.
    writing: bool,
    /// The revision the window's last write left.
    pub written: Option<Revision>,
    /// The revisions the store stood at before the window's writes alone
    /// moved it to `written`.
    before: Vec<Revision>,
    pub error: Option<String>,
}

impl Table {
    pub fn new(record: Record, project: PathBuf) -> Self {
        Self {
            record,
            project,
            sort: None,
            window: None,
            limit: PAGE,
            asked: None,
            next: 0,
            writes: VecDeque::new(),
            writing: false,
            written: None,
            before: Vec::new(),
            error: None,
        }
    }

    /// The rows read so far, from the first.
    pub fn window(&self) -> Option<&Page> {
        self.window.as_ref()
    }

    /// Ask for the first rows, unless they are held or asked for.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if self.window.is_none() && self.asked.is_none() {
            self.ask(cx);
        }
    }

    /// Ask for [`PAGE`] more rows than the window holds, where the table has
    /// more and no read is asked.
    pub fn more(&mut self, cx: &mut Context<Self>) {
        let short = self
            .window
            .as_ref()
            .is_some_and(|window| (window.rows.len() as i64) < window.total);
        if short && self.asked.is_none() {
            self.limit = self
                .window
                .as_ref()
                .map_or(0, |window| window.rows.len() as i64)
                + PAGE;
            self.ask(cx);
        }
    }

    /// Ask for at least `rows` rows, where the window holds fewer.
    pub fn reach(&mut self, rows: i64, cx: &mut Context<Self>) {
        if rows > self.limit {
            self.limit = rows;
            self.ask(cx);
        }
    }

    /// Whether a read is asked and not yet answered.
    pub fn reading(&self) -> bool {
        self.asked.is_some()
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        self.next += 1;
        let ticket = self.next;
        self.asked = Some(ticket);
        let read = self.read(0, self.limit, cx);
        cx.spawn(async move |this, cx| {
            let page = read.await;
            let _ = this.update(cx, |this, cx| this.paged(ticket, page, cx));
        })
        .detach();
    }

    /// Ask the runtime for `limit` rows from `offset` in the order on screen;
    /// the future resolves once a poll takes the answer.
    pub fn read(
        &self,
        offset: i64,
        limit: i64,
        cx: &mut App,
    ) -> impl Future<Output = Result<Page, String>> + use<> {
        let (project, table, sort) = (
            self.project.clone(),
            self.record.key.clone(),
            self.sort.clone(),
        );
        let answer = Host::ask(cx, move |runtime, ticket| {
            runtime.read_page(Home::Project(project), table, sort, offset, limit, ticket)
        });
        async move {
            match answer.await {
                Ok(Event::Paged { page, .. }) => page,
                _ => Err("the page was not answered".to_owned()),
            }
        }
    }

    /// Take the answer to the read `ticket`. An answer to a read asked for
    /// since is dropped; every other notifies.
    fn paged(&mut self, ticket: u64, page: Result<Page, String>, cx: &mut Context<Self>) {
        if self.asked != Some(ticket) {
            return;
        }
        self.asked = None;
        match page {
            Ok(page) => self.window = Some(page),
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    pub fn set_sort(&mut self, sort: Option<Sort>, cx: &mut Context<Self>) {
        if self.sort != sort {
            self.sort = sort;
            self.reload(cx);
            cx.notify();
        }
    }

    /// Take the record as it stands, and ask for the window again.
    pub fn adopt(&mut self, record: Record, cx: &mut Context<Self>) {
        let changed = self.record != record;
        self.record = record;
        self.reload(cx);
        if changed {
            cx.notify();
        }
    }

    /// Ask for the window again, where it is held or asked for, with a sort
    /// on a column the table no longer has let go.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(sort) = &self.sort
            && !self
                .record
                .columns
                .iter()
                .any(|column| column.name == sort.column)
        {
            self.sort = None;
        }
        if self.window.is_some() || self.asked.is_some() {
            self.ask(cx);
        }
    }

    /// Queue `write` behind the writes queued before it; whether it is to be
    /// asked now.
    pub fn queue(&mut self, write: Write, reply: Reply) -> bool {
        self.writes.push_back((write, reply));
        !self.writing
    }

    /// The next write queued, taken as asked. A revision it carries that the
    /// window's writes alone moved the store from becomes the one they left.
    pub fn next_write(&mut self) -> Option<(Write, Reply)> {
        if self.writing {
            return None;
        }
        let (mut write, reply) = self.writes.pop_front()?;
        if let Some(revision) = write.revision_mut()
            && self.moved(*revision)
            && let Some(written) = self.written
        {
            *revision = written;
        }
        self.writing = true;
        Some((write, reply))
    }

    /// Take what the write asked came to; `None` where it failed.
    pub fn wrote(&mut self, answer: Option<&Answer>) {
        self.writing = false;
        if let Some(answer) = answer {
            if self.written != Some(answer.from) {
                self.before.clear();
            }
            self.before.push(answer.from);
            self.written = Some(answer.to);
        }
    }

    /// Whether the window's writes alone moved the store from `revision` to
    /// [`Self::written`].
    pub fn moved(&self, revision: Revision) -> bool {
        self.before.contains(&revision)
    }

    /// The edit that writes `text` into a cell; empty text clears it.
    pub fn cell_edit(rowid: i64, column: String, text: String) -> Edit {
        let value = if text.is_empty() {
            Value::Null
        } else {
            Value::String(text)
        };
        Edit {
            rowid,
            column,
            value,
        }
    }

    /// A column name no column of the table has yet.
    pub fn fresh_column(&self) -> String {
        let mut name = COLUMN.to_owned();
        for n in 2.. {
            if !self
                .record
                .columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(&name))
            {
                break;
            }
            name = format!("{COLUMN} {n}");
        }
        name
    }
}
