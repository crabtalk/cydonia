use crate::model::{host::Host, project::Machine};
use artifact::table::{
    Table as Record,
    rows::{Continuation, Edit, Page, Revision},
};
use bezel::gpui::{App, Context};
use futures::channel::oneshot;
use protocol::{
    table::{Answer, Event, Sort, Write},
    tables,
};
use serde_json::{Map, Value};
use std::{collections::VecDeque, mem, path::PathBuf};

pub const PAGE: i64 = 200;

/// Where the answer to a queued write goes.
pub type Reply = oneshot::Sender<Result<Answer, String>>;

/// A table of a project as the window holds it: its record and its rows read
/// so far, from the first, at one revision. The window's
/// writes to the table are asked one at a time, in the order they were
/// queued. The cells, rows and column widths they write are held from the
/// moment they are queued until a page asked after their answer lands, or
/// they fail.
pub struct Table {
    /// The record as last adopted, with the column widths the writes held
    /// over it.
    pub record: Record,
    /// The record as last adopted.
    adopted: Record,
    /// The machine of its project.
    pub machine: Machine,
    /// The project's path, as the runtime's `tables` calls name it.
    pub project: PathBuf,
    pub sort: Option<Sort>,
    /// The rows read, with the cells the writes held write over them.
    window: Option<Page>,
    /// Values underneath the pending edits in `window`, in write order.
    cell_backups: Vec<(usize, usize, Value)>,
    /// How many rows the window asks for.
    limit: i64,
    /// The read last asked and not yet answered, by the number it was given,
    /// and the number of writes answered when it was asked.
    asked: Option<(u64, u64)>,
    next: u64,
    /// The writes queued and not yet asked.
    writes: VecDeque<(Write, Reply)>,
    /// Whether a write is asked and not yet answered.
    writing: bool,
    /// How many writes were queued, and how many answered.
    queued: u64,
    answered: u64,
    /// The cells and the rows of the writes not yet read back, by the
    /// number each write was queued as.
    held: Vec<(u64, Held)>,
    /// Changes when previously loaded rows may draw differently at the
    /// same revision.
    pub drawn: u64,
    /// The revision the window's last write left.
    pub written: Option<Revision>,
    /// The revisions the store stood at before the window's writes alone
    /// moved it to `written`.
    before: Vec<Revision>,
    pub error: Option<String>,
}

impl Table {
    pub fn new(record: Record, machine: Machine, project: PathBuf) -> Self {
        Self {
            adopted: record.clone(),
            record,
            machine,
            project,
            sort: None,
            window: None,
            cell_backups: Vec::new(),
            limit: PAGE,
            asked: None,
            next: 0,
            writes: VecDeque::new(),
            writing: false,
            queued: 0,
            answered: 0,
            held: Vec::new(),
            drawn: 0,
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
            self.ask(false, cx);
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
            self.ask(true, cx);
        }
    }

    /// Ask for at least `rows` rows, where the window holds fewer.
    pub fn reach(&mut self, rows: i64, cx: &mut Context<Self>) {
        if rows > self.limit {
            self.limit = rows;
            self.ask(self.asked.is_none(), cx);
        }
    }

    /// Whether a read is asked and not yet answered.
    pub fn reading(&self) -> bool {
        self.asked.is_some()
    }

    /// The rows the writes held append, after the rows read, by column name.
    pub fn adding(&self) -> impl Iterator<Item = &Map<String, Value>> {
        self.held.iter().flat_map(|(_, held)| match held {
            Held::Rows(rows) => rows.as_slice(),
            Held::Cells(_) | Held::Width { .. } => &[],
        })
    }

    fn ask(&mut self, extend: bool, cx: &mut Context<Self>) {
        self.next += 1;
        let ticket = self.next;
        self.asked = Some((ticket, self.answered));
        let read = self
            .window
            .as_ref()
            .filter(|_| extend)
            .and_then(|page| {
                Some(Read::More {
                    after: page.continuation()?,
                    limit: self.limit - page.rows.len() as i64,
                })
            })
            .unwrap_or(Read::Page {
                offset: 0,
                limit: self.limit,
            });
        let answer = self.request(read, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| this.paged(ticket, answer, cx));
        })
        .detach();
    }

    fn request(&self, read: Read, cx: &mut App) -> oneshot::Receiver<Event> {
        let project = self.project.clone();
        let table = self.record.key.clone();
        let sort = self.sort.clone();
        Host::ask(cx, self.machine, move |ticket| match read {
            Read::Page { offset, limit } => tables::Request::read_page {
                project,
                table,
                sort,
                offset,
                limit,
                ticket,
            },
            Read::More { after, limit } => tables::Request::read_more {
                project,
                table,
                sort,
                after,
                limit,
                ticket,
            },
        })
    }

    /// Ask the runtime for `limit` rows from `offset` in the order on screen;
    /// the future resolves once a poll takes the answer.
    pub fn read(
        &self,
        offset: i64,
        limit: i64,
        cx: &mut App,
    ) -> impl Future<Output = Result<Page, String>> + use<> {
        let answer = self.request(Read::Page { offset, limit }, cx);
        async move {
            match answer.await {
                Ok(Event::Paged { page, .. }) => page,
                _ => Err("the page was not answered".to_owned()),
            }
        }
    }

    /// Superseded reads cannot change the rows on screen.
    fn paged(
        &mut self,
        ticket: u64,
        answer: Result<Event, oneshot::Canceled>,
        cx: &mut Context<Self>,
    ) {
        let Some((_, answered)) = self.asked.filter(|(asked, _)| *asked == ticket) else {
            return;
        };
        self.asked = None;
        match answer {
            Ok(Event::Paged { page: Ok(page), .. }) => {
                self.held.retain(|(write, _)| *write > answered);
                self.cell_backups.clear();
                self.window = Some(page);
                self.hold();
            }
            Ok(Event::Continued {
                rows: Ok(Some(rows)),
                ..
            }) => {
                let page = self.window.as_mut().expect("a continuation has a page");
                page.rows.extend(rows);
                let held = self.held.len();
                self.held.retain(|(write, _)| *write > answered);
                if self.held.len() != held {
                    self.hold();
                }
            }
            Ok(Event::Continued { rows: Ok(None), .. }) => {
                self.ask(false, cx);
                return;
            }
            Ok(Event::Paged {
                page: Err(error), ..
            })
            | Ok(Event::Continued {
                rows: Err(error), ..
            }) => self.error = Some(error),
            _ => self.error = Some("the page was not answered".to_owned()),
        }
        cx.notify();
    }

    /// Draw the cells and the widths the writes held over the rows read and
    /// the record adopted.
    fn hold(&mut self) {
        self.drawn += 1;
        self.record = self.adopted.clone();
        for (_, held) in &self.held {
            if let Held::Width { column, width } = held {
                self.record
                    .column_layout
                    .settings
                    .entry(column.clone())
                    .or_default()
                    .width = Some(*width);
            }
        }
        let Some(page) = self.window.as_mut() else {
            return;
        };
        for (row, column, value) in self.cell_backups.drain(..).rev() {
            page.rows[row].cells[column] = value;
        }
        for (_, held) in &self.held {
            let Held::Cells(edits) = held else { continue };
            for edit in edits {
                let Some(column) = page.columns.iter().position(|c| c.name == edit.column) else {
                    continue;
                };
                let Some((row, record)) = page
                    .rows
                    .iter_mut()
                    .enumerate()
                    .find(|(_, row)| row.rowid == edit.rowid)
                else {
                    continue;
                };
                let Some(cell) = record.cells.get_mut(column) else {
                    continue;
                };
                let value = page.columns[column]
                    .kind
                    .value(&edit.value)
                    .unwrap_or_else(|_| edit.value.clone());
                let previous = mem::replace(cell, value);
                self.cell_backups.push((row, column, previous));
            }
        }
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
        let drawn = self.record.clone();
        self.adopted = record;
        self.hold();
        let changed = self.record != drawn;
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
            self.ask(false, cx);
        }
    }

    /// Queue `write` behind the writes queued before it; whether it is to be
    /// asked now.
    pub fn queue(&mut self, write: Write, reply: Reply) -> bool {
        self.queued += 1;
        let held = match &write {
            Write::Cells { edits, .. } => Some(Held::Cells(edits.clone())),
            Write::Insert(rows) => Some(Held::Rows(rows.clone())),
            Write::ColumnWidth { column, width } => Some(Held::Width {
                column: column.clone(),
                width: *width,
            }),
            _ => None,
        };
        if let Some(held) = held {
            self.held.push((self.queued, held));
            self.hold();
        }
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

    /// Take what the write asked came to, and the table as it left it; `None`
    /// where it failed. The rows are not asked for again.
    pub fn wrote(&mut self, made: Option<(&Answer, &Record)>) {
        self.writing = false;
        self.answered += 1;
        if made.is_none() {
            let failed = self.answered;
            self.held.retain(|(write, _)| *write != failed);
            self.hold();
        }
        if let Some((answer, record)) = made {
            if record.key == self.adopted.key {
                self.adopted = record.clone();
                self.hold();
            }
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
}

enum Read {
    Page { offset: i64, limit: i64 },
    More { after: Continuation, limit: i64 },
}

/// What a write the window queued puts in the table.
enum Held {
    Cells(Vec<Edit>),
    Rows(Vec<Map<String, Value>>),
    Width { column: String, width: u32 },
}
