//! A Check column's checkbox, a Date column's picker and a Select column's
//! option picker.

use crate::{model::table::Table, view::table::TableView};
use artifact::table::rows::Revision;
use bezel::{
    gpui::{
        AnyElement, AppContext as _, Context, Entity, SharedString, Subscription, Window,
        prelude::*,
    },
    theme::Theme,
    ui::{
        date::{Calendar, CalendarEvent, Date},
        multi_select::{Check, Choice, MultiSelect, MultiSelectEvent},
        popover,
        widgets::Controls as _,
    },
};
use protocol::table::Write;
use serde_json::Value;

/// A date cell holds unix seconds; a day is this many of them.
const SECONDS_A_DAY: i64 = 86_400;

/// The date picker, open in one Date cell.
pub(super) struct Picking {
    pub(super) rowid: i64,
    pub(super) column: String,
    revision: Revision,
    pub(super) calendar: Entity<Calendar>,
    _events: Subscription,
}

/// Whether a check cell's value is on.
pub(super) fn checked(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(on)) => *on,
        Some(Value::Number(number)) => number.as_i64() == Some(1),
        Some(Value::String(text)) => matches!(text.as_str(), "1" | "true"),
        _ => false,
    }
}

/// The day `seconds` falls on, in UTC.
fn day_of(seconds: i64) -> Date {
    Date::from_days(seconds.div_euclid(SECONDS_A_DAY))
}

impl TableView {
    /// Turn the check at `rowid` in `column` the other way.
    pub(super) fn toggle_check(
        &mut self,
        rowid: i64,
        column: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(revision) = self.page(cx).map(|page| page.revision) else {
            return;
        };
        self.write(
            Write::Cells {
                edits: vec![artifact::table::rows::Edit {
                    rowid,
                    column: column.to_owned(),
                    value: Value::Bool(!on),
                }],
                revision: Some(revision),
            },
            cx,
        );
    }

    /// The checkbox a check cell is.
    pub(super) fn checkbox(
        &self,
        rowid: i64,
        column: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let column = column.to_owned();
        theme
            .checkbox(on)
            .id(("table-check", rowid as u64))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_check(rowid, &column, on, cx);
            }))
            .into_any_element()
    }

    /// Open the date picker in the cell at `rowid` in `column`, on the day it
    /// holds.
    pub(super) fn pick_date(
        &mut self,
        rowid: i64,
        column: &str,
        held: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(revision) = self.page(cx).map(|page| page.revision) else {
            return;
        };
        let today = chrono::Utc::now().date_naive();
        let today = day_of(
            today
                .and_hms_opt(0, 0, 0)
                .map_or(0, |midnight| midnight.and_utc().timestamp()),
        );
        let calendar = cx.new(|cx| {
            let calendar = Calendar::new(today, cx);
            match held {
                Some(seconds) => calendar.with_selection(day_of(seconds)),
                None => calendar,
            }
        });
        calendar.update(cx, |calendar, cx| calendar.open(window, cx));
        let events = cx.subscribe_in(
            &calendar,
            window,
            |this, _, event: &CalendarEvent, window, cx| {
                if let CalendarEvent::Selected(day) = event
                    && let Some(open) = this.dating.as_ref()
                {
                    let write = Write::Cells {
                        edits: vec![Table::cell_edit(
                            open.rowid,
                            open.column.clone(),
                            (day.to_days() * SECONDS_A_DAY).to_string(),
                        )],
                        revision: Some(open.revision),
                    };
                    this.write(write, cx);
                }
                this.dating = None;
                window.focus(&this.grid.focus, cx);
                cx.notify();
            },
        );
        self.dating = Some(Picking {
            rowid,
            column: column.to_owned(),
            revision,
            calendar,
            _events: events,
        });
        cx.notify();
    }

    /// The date picker, where it is open in the cell at `rowid` in `column`.
    pub(super) fn date_picker(&self, rowid: i64, column: &str) -> Option<AnyElement> {
        let open = self.dating.as_ref()?;
        (open.rowid == rowid && open.column == column)
            .then(|| open.calendar.clone().into_any_element())
    }
}

/// The option picker, open under one Select cell.
pub(super) struct Choosing {
    pub(super) rowid: i64,
    column: String,
    revision: Revision,
    select: Entity<MultiSelect>,
    _events: Subscription,
}

impl TableView {
    /// Open the option picker under the cell at `rowid` in `column`: the
    /// column's options, the cell's own checked, and a row creating the option
    /// typed where none is called that.
    pub(super) fn pick_option(
        &mut self,
        rowid: i64,
        column: &str,
        held: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(revision) = self.page(cx).map(|page| page.revision) else {
            return;
        };
        let choices: Vec<Choice> = self
            .source
            .read(cx)
            .record
            .column_layout
            .settings
            .get(column)
            .map(|display| display.select_options.clone())
            .unwrap_or_default()
            .into_iter()
            .map(|option| Choice {
                check: match held == Some(option.as_str()) {
                    true => Check::On,
                    false => Check::Off,
                },
                name: option.into(),
                count: None,
            })
            .collect();
        let select = cx.new(|cx| {
            MultiSelect::new(choices, cx)
                .with_plain_rows()
                .with_placeholder("Search or create an option…")
                .with_create(|typed| {
                    let typed = typed.trim();
                    (!typed.is_empty()).then(|| SharedString::from(typed.to_owned()))
                })
        });
        select.update(cx, |select, cx| select.reset(window, cx));
        let events = cx.subscribe_in(
            &select,
            window,
            |this, _, event: &MultiSelectEvent, window, cx| {
                let value = match event {
                    MultiSelectEvent::Toggled { name, on: true }
                    | MultiSelectEvent::Created(name) => Some(name.to_string()),
                    MultiSelectEvent::Toggled { on: false, .. } => Some(String::new()),
                    MultiSelectEvent::Dismissed => None,
                    _ => return,
                };
                if let Some(value) = value
                    && let Some(open) = this.choosing.get()
                {
                    let (rowid, column, revision) =
                        (open.rowid, open.column.clone(), open.revision);
                    this.choose_option(rowid, &column, &value, revision, cx);
                }
                popover::close_popup(this, cx, |this: &mut Self| &mut this.choosing);
                window.focus(&this.grid.focus, cx);
            },
        );
        self.choosing.open(Choosing {
            rowid,
            column: column.to_owned(),
            revision,
            select,
            _events: events,
        });
        cx.notify();
    }

    /// Put `option` in the cell at `rowid` in `column`, or clear it for an
    /// empty one. An option the column does not have yet becomes one.
    pub(super) fn choose_option(
        &mut self,
        rowid: i64,
        column: &str,
        option: &str,
        revision: Revision,
        cx: &mut Context<Self>,
    ) {
        let write = Write::Cells {
            edits: vec![Table::cell_edit(
                rowid,
                column.to_owned(),
                option.to_owned(),
            )],
            revision: Some(revision),
        };
        self.write(write, cx);
    }

    /// The option picker, anchored under the cell at `rowid` in `column`,
    /// while it is open there.
    pub(super) fn option_picker(&self, rowid: i64, column: &str) -> Option<AnyElement> {
        let open = self.choosing.get()?;
        (open.rowid == rowid && open.column == column).then(|| {
            popover::anchored_menu_below(
                "table-option-picker",
                open.select.clone().into_any_element(),
                self.choosing.closing_since(),
            )
        })
    }
}
