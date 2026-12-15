use crate::view::table::{TableView, grid::Range, text};
use artifact::table::{
    ColType,
    rows::{Edit, Page, Revision},
};
use bezel::{
    gpui::{App, ClipboardItem, Context, Window},
    ui::input,
};
use protocol::table::Write;
use serde_json::{Number, Value};

#[derive(Default)]
pub(super) struct Clipboard {
    pub(super) error: Option<String>,
    pub(super) undo: Option<PasteUndo>,
    /// The number the last paste was given.
    pastes: u64,
}

pub(super) struct PasteUndo {
    /// The number of the paste it undoes.
    paste: u64,
    /// The revision the paste left, once it is answered.
    revision: Option<Revision>,
    edits: Vec<Edit>,
}

impl TableView {
    pub(super) fn copy_cells(
        &mut self,
        _: &input::Copy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.grid.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        self.clipboard.error = self.copy_block(cx).err();
        cx.notify();
    }

    /// Ask for the selected rows, and write them to the clipboard when they
    /// arrive at the revision the selection was drawn from.
    fn copy_block(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let range = self.clipboard_range(cx)?.clone();
        let table = self.source.read(cx);
        let page = self.page(cx).ok_or("The table could not be loaded")?;
        let order = table.record.column_layout.order(&page.columns);
        let (rows, _) = range
            .limits(&page.columns, &order)
            .ok_or("The selected columns changed")?;
        let read = self.source.update(cx, |table, cx| {
            table.read(*rows.start(), rows.end() - rows.start() + 1, cx)
        });
        cx.spawn(async move |this, cx| {
            let page = read.await;
            let _ = this.update(cx, |this, cx| {
                match page.and_then(|page| this.copied(&range, &page, cx)) {
                    Ok(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.clipboard.error = None;
                    }
                    Err(error) => this.clipboard.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn copied(&self, range: &Range, page: &Page, cx: &App) -> Result<String, String> {
        if !self.selects(range, page.revision, cx) {
            return Err("The table changed. Select the cells again.".into());
        }
        let order = self
            .source
            .read(cx)
            .record
            .column_layout
            .order(&page.columns);
        let (_, columns) = range
            .limits(&page.columns, &order)
            .ok_or("The selected columns changed")?;
        let mut writer = csv::WriterBuilder::new()
            .delimiter(b'\t')
            .from_writer(Vec::new());
        for row in &page.rows {
            let record = columns
                .clone()
                .map(|column| row.cells.get(order[column]).map(text).unwrap_or_default());
            writer
                .write_record(record)
                .map_err(|error| error.to_string())?;
        }
        let bytes = writer.into_inner().map_err(|error| error.to_string())?;
        String::from_utf8(bytes).map_err(|error| error.to_string())
    }

    pub(super) fn paste_cells(
        &mut self,
        _: &input::Paste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.grid.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        let Some(raw) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        self.clipboard.error = self.paste_block(&raw, cx).err();
        cx.notify();
    }

    /// Ask for the rows the copied cells land on, and write them over those
    /// rows when they arrive at the revision the selection was drawn from.
    fn paste_block(&mut self, raw: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let range = self.clipboard_range(cx)?.clone();
        let table = self.source.read(cx);
        let page = self.page(cx).ok_or("The table could not be loaded")?;
        let order = table.record.column_layout.order(&page.columns);
        let column = order
            .iter()
            .position(|&ix| page.columns[ix].name == range.active.column)
            .ok_or("The selected column changed")?;
        let (records, width) = read_block(raw)?;
        if records.is_empty() {
            return Ok(());
        }
        if width > order.len() - column || records.len() as i64 > page.total - range.active.row {
            return Err("The copied cells do not fit in the table.".into());
        }
        let read = self.source.update(cx, |table, cx| {
            table.read(range.active.row, records.len() as i64, cx)
        });
        cx.spawn(async move |this, cx| {
            let targets = read.await;
            let _ = this.update(cx, |this, cx| {
                this.clipboard.error = targets
                    .and_then(|targets| this.paste_over(&range, &records, width, &targets, cx))
                    .err();
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn paste_over(
        &mut self,
        range: &Range,
        records: &[Option<csv::StringRecord>],
        width: usize,
        targets: &Page,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.selects(range, targets.revision, cx)
            || targets.rows.len() != records.len()
            || targets.rows.first().map(|row| row.rowid) != Some(range.active.rowid)
        {
            return Err("The table changed. Select the starting cell again.".into());
        }
        let layout = &self.source.read(cx).record.column_layout;
        let order = layout.order(&targets.columns);
        let column = order
            .iter()
            .position(|&ix| targets.columns[ix].name == range.active.column)
            .ok_or("The selected column changed")?;
        if width > order.len() - column {
            return Err("The copied cells do not fit in the table.".into());
        }
        let mut edits = Vec::new();
        let mut undo = Vec::new();
        for (row_index, (record, target)) in records.iter().zip(&targets.rows).enumerate() {
            for (field, &ix) in order[column..column + width].iter().enumerate() {
                let input = record
                    .as_ref()
                    .and_then(|record| record.get(field))
                    .unwrap_or_default();
                let column = &targets.columns[ix];
                let options = layout
                    .settings
                    .get(&column.name)
                    .map(|settings| settings.select_options.as_slice())
                    .unwrap_or_default();
                let Some(value) = paste_value(input, column.kind, options) else {
                    let row_number = range.active.row + row_index as i64 + 1;
                    return Err(format!(
                        "Invalid {} value for {} in row {row_number}.",
                        column.kind.name(),
                        column.name
                    ));
                };
                let old = &target.cells[ix];
                if *old != value {
                    edits.push(Edit {
                        rowid: target.rowid,
                        column: column.name.clone(),
                        value,
                    });
                    undo.push(Edit {
                        rowid: target.rowid,
                        column: column.name.clone(),
                        value: old.clone(),
                    });
                }
            }
        }
        if edits.is_empty() {
            return Ok(());
        }
        self.write_clipboard_batch(edits, targets.revision, Some(undo), cx);
        Ok(())
    }

    pub(super) fn undo_paste(
        &mut self,
        _: &input::Undo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.grid.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        let Some(PasteUndo {
            revision: Some(revision),
            edits,
            ..
        }) = self.clipboard.undo.take_if(|undo| undo.revision.is_some())
        else {
            return;
        };
        self.write_clipboard_batch(edits, revision, None, cx);
        cx.notify();
    }

    fn clipboard_range(&self, cx: &App) -> Result<&Range, String> {
        let page = self.page(cx).ok_or("The table could not be loaded")?;
        let table = self.source.read(cx);
        let range = self.grid.range.as_ref().ok_or("Select a cell first.")?;
        if !range.current(page.revision, table.sort.as_ref()) {
            return Err("The table changed. Select the cells again.".into());
        }
        Ok(range)
    }

    /// Whether the grid still selects what `range` does, drawn from
    /// `revision`.
    fn selects(&self, range: &Range, revision: Revision, cx: &App) -> bool {
        self.grid.range.as_ref().is_some_and(|held| {
            held.anchor == range.anchor
                && held.active == range.active
                && held.current(revision, self.source.read(cx).sort.as_ref())
        })
    }

    /// Queue `edits` drawn from `revision`; a failure is the clipboard's.
    /// `undo`, where given, is held as the paste's undo once it is answered.
    fn write_clipboard_batch(
        &mut self,
        edits: Vec<Edit>,
        revision: Revision,
        undo: Option<Vec<Edit>>,
        cx: &mut Context<Self>,
    ) {
        let written = self.written(
            Write::Cells {
                edits,
                revision: Some(revision),
            },
            cx,
        );
        self.clipboard.pastes += 1;
        let paste = self.clipboard.pastes;
        self.clipboard.undo = undo.map(|edits| PasteUndo {
            paste,
            revision: None,
            edits,
        });
        cx.spawn(async move |this, cx| {
            let written = written.await;
            let _ = this.update(cx, |this, cx| {
                match written {
                    Ok(answer) => {
                        if let Some(undo) = &mut this.clipboard.undo
                            && undo.paste == paste
                        {
                            undo.revision = Some(answer.to);
                        }
                    }
                    Err(error) => this.clipboard.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn read_block(raw: &str) -> Result<(Vec<Option<csv::StringRecord>>, usize), String> {
    let bytes = raw.as_bytes();
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b'\t')
        .has_headers(false)
        .from_reader(bytes);
    let mut records = Vec::new();
    let mut width = 1;
    loop {
        let start = reader.position().byte() as usize;
        let mut remaining = &bytes[start..];
        if start > 0 && bytes[start - 1] == b'\r' {
            remaining = remaining.strip_prefix(b"\n").unwrap_or(remaining);
        }
        // The CSV reader skips empty records. A blank clipboard row clears its cells.
        while let Some(after) = remaining
            .strip_prefix(b"\r\n")
            .or_else(|| remaining.strip_prefix(b"\n"))
            .or_else(|| remaining.strip_prefix(b"\r"))
        {
            records.push(None);
            remaining = after;
        }
        let mut record = csv::StringRecord::new();
        if !reader
            .read_record(&mut record)
            .map_err(|error| format!("Could not paste the copied cells. {error}"))?
        {
            break;
        }
        width = record.len();
        records.push(Some(record));
    }
    Ok((records, width))
}

fn paste_value(raw: &str, kind: ColType, options: &[String]) -> Option<Value> {
    if raw.is_empty() {
        return Some(Value::Null);
    }
    let trimmed = raw.trim();
    match kind {
        ColType::Text | ColType::Url | ColType::Article => Some(Value::String(raw.to_owned())),
        ColType::Select => options
            .iter()
            .any(|option| option == raw)
            .then(|| Value::String(raw.to_owned())),
        ColType::Number => trimmed
            .parse::<i64>()
            .ok()
            .map(Number::from)
            .or_else(|| trimmed.parse::<f64>().ok().and_then(Number::from_f64))
            .map(Value::Number),
        ColType::Date => trimmed
            .parse::<i64>()
            .ok()
            .or_else(|| {
                chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
                    .ok()
                    .and_then(|date| date.and_hms_opt(0, 0, 0))
                    .map(|date| date.and_utc().timestamp())
            })
            .map(Value::from),
        ColType::Check if trimmed == "1" || trimmed.eq_ignore_ascii_case("true") => {
            Some(Value::Bool(true))
        }
        ColType::Check if trimmed == "0" || trimmed.eq_ignore_ascii_case("false") => {
            Some(Value::Bool(false))
        }
        ColType::Check => None,
    }
}
