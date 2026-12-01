use crate::{
    data::{Edit, Page, Table as Record},
    model::host::Host,
};
use bezel::gpui::{App, Context};
use protocol::{table::Sort, tables::Handler as _};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

pub const PAGE: i64 = 200;
const COLUMN: &str = "Column";

/// A table of a project as the window holds it: its record and the pages of
/// it read so far. Pages not yet held are asked of the runtime and arrive
/// through [`Table::paged`].
pub struct Table {
    pub record: Record,
    /// The project's path, as the runtime's `tables` calls name it.
    pub project: PathBuf,
    pub sort: Option<Sort>,
    pages: BTreeMap<i64, Page>,
    /// The ticket of the read last asked for each offset not yet answered.
    asked: BTreeMap<i64, u64>,
    next: u64,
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

    fn ask(&mut self, offset: i64, cx: &mut App) {
        self.next += 1;
        let ticket = self.next;
        self.asked.insert(offset, ticket);
        let (project, table, sort) = (
            self.project.clone(),
            self.record.key.clone(),
            self.sort.clone(),
        );
        Host::run(cx, |runtime| {
            runtime.read_page(project, table, sort, offset, PAGE, ticket)
        });
    }

    /// Take the answer to the read `ticket` asked for `offset`. An answer to
    /// a read asked for since, or let go, is dropped.
    pub fn paged(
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
                if self.pages.get(&offset) != Some(&page) {
                    self.pages.insert(offset, page);
                    cx.notify();
                }
            }
            Err(error) => {
                if self.error.as_ref() != Some(&error) {
                    self.error = Some(error);
                    cx.notify();
                }
            }
        }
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

    fn reload_pages(&mut self, cx: &mut App) {
        for offset in self.held_offsets() {
            self.ask(offset, cx);
        }
    }

    /// Read every page held again now, on this thread, dropping the reads
    /// asked for before.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let offsets = self.held_offsets();
        self.asked.clear();
        for offset in offsets {
            let page = self.read_rows(offset, PAGE, cx);
            match page {
                Ok(page) => {
                    self.pages.insert(offset, page);
                }
                Err(error) => self.error = Some(error),
            }
        }
        cx.notify();
    }

    /// `limit` rows from `offset` in the order on screen, read now.
    pub fn read_rows(&self, offset: i64, limit: i64, cx: &App) -> Result<Page, String> {
        cx.global::<Host>().runtime.table_page(
            &self.project,
            &self.record.key,
            self.sort.as_ref(),
            offset,
            limit,
        )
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
