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
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};

pub const PAGE: i64 = 200;
const COLUMN: &str = "Column";

/// Where the answer to a queued write goes.
pub type Reply = oneshot::Sender<Result<Answer, String>>;

/// A table of a project as the window holds it: its record and the pages of
/// it read so far. Pages not yet held are asked of the runtime and arrive
/// later; each held page is asked again when the record is adopted. The
/// window's writes to it are asked one at a time, in the order they were
/// queued.
pub struct Table {
    pub record: Record,
    /// The project's path, as the runtime's `tables` calls name it.
    pub project: PathBuf,
    pub sort: Option<Sort>,
    pages: BTreeMap<i64, Page>,
    /// The read last asked for each offset not yet answered, by the number
    /// it was given.
    asked: BTreeMap<i64, u64>,
    next: u64,
    /// The writes queued and not yet asked.
    writes: VecDeque<(Write, Reply)>,
    /// Whether a write is asked and not yet answered.
    pub writing: bool,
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
            pages: BTreeMap::new(),
            asked: BTreeMap::new(),
            next: 0,
            writes: VecDeque::new(),
            writing: false,
            written: None,
            before: Vec::new(),
            error: None,
        }
    }

    pub fn page(&self, offset: i64) -> Option<&Page> {
        self.pages.get(&offset)
    }

    pub fn last_page(&self) -> i64 {
        (self.record.rows.saturating_sub(1) / PAGE) * PAGE
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.load_page(0, cx);
    }

    /// Ask for the page at `offset`, unless it is held or asked for.
    pub fn load_page(&mut self, offset: i64, cx: &mut Context<Self>) {
        if !self.pages.contains_key(&offset) && !self.asked.contains_key(&offset) {
            self.ask(offset, cx);
        }
    }

    /// Whether a read of the page at `offset` is asked and not yet answered.
    pub fn reading(&self, offset: i64) -> bool {
        self.asked.contains_key(&offset)
    }

    fn ask(&mut self, offset: i64, cx: &mut Context<Self>) {
        self.next += 1;
        let ticket = self.next;
        self.asked.insert(offset, ticket);
        let read = self.read(offset, PAGE, cx);
        cx.spawn(async move |this, cx| {
            let page = read.await;
            let _ = this.update(cx, |this, cx| this.paged(ticket, offset, page, cx));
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

    /// Take the answer to the read `ticket` asked for `offset`. An answer to
    /// a read asked for since, or let go, is dropped; every other notifies.
    fn paged(
        &mut self,
        ticket: u64,
        offset: i64,
        page: Result<Page, String>,
        cx: &mut Context<Self>,
    ) {
        if self.asked.get(&offset) != Some(&ticket) {
            return;
        }
        self.asked.remove(&offset);
        match page {
            Ok(page) => {
                self.pages.insert(offset, page);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    pub fn set_sort(&mut self, sort: Option<Sort>, cx: &mut Context<Self>) {
        if self.sort != sort {
            self.sort = sort;
            self.reload_pages(cx);
            cx.notify();
        }
    }

    /// Take the record as it stands, and ask again for every page held.
    pub fn adopt(&mut self, record: Record, cx: &mut Context<Self>) {
        let changed = self.record != record;
        self.record = record;
        self.reload_pages(cx);
        if changed {
            cx.notify();
        }
    }

    /// The offsets of the pages held that the table still reaches, and its
    /// last page; the rest let go, and their sort checked against the
    /// columns.
    fn held_offsets(&mut self) -> Vec<i64> {
        if let Some(sort) = &self.sort
            && !self
                .record
                .columns
                .iter()
                .any(|column| column.name == sort.column)
        {
            self.sort = None;
        }
        if self.pages.is_empty() && self.asked.is_empty() {
            return Vec::new();
        }
        let last = self.last_page();
        let mut offsets: Vec<_> = self
            .pages
            .keys()
            .chain(self.asked.keys())
            .copied()
            .filter(|offset| *offset <= last)
            .collect();
        offsets.push(last);
        offsets.sort_unstable();
        offsets.dedup();
        self.pages.retain(|offset, _| *offset <= last);
        offsets
    }

    fn reload_pages(&mut self, cx: &mut Context<Self>) {
        for offset in self.held_offsets() {
            self.ask(offset, cx);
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
