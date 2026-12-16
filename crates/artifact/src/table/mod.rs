//! The project's tables: what a column may hold, and what a table is.
//! [`rows`] holds what is in one.
//!
//! A table's `key` is its SQL identifier; its `name` is display text.

use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

mod range;
pub mod rows;
#[cfg(feature = "store")]
pub mod store;

pub use range::{NotARange, Range};

pub const MAX_DECIMAL_PLACES: u8 = 6;

/// Where a table database is: a project's `.cydonia/`, or an app's own
/// directory.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Home {
    Project(PathBuf),
    App(PathBuf),
}

/// The declared type is stored in the SQLite catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColType {
    Text,
    Number,
    Date,
    Check,
    Url,
    Select,
    /// One article of the table's project, held as its reference: `#12`.
    Article,
}

impl ColType {
    pub const ALL: [Self; 7] = [
        Self::Text,
        Self::Number,
        Self::Date,
        Self::Check,
        Self::Url,
        Self::Select,
        Self::Article,
    ];

    /// What the type is called where a person chooses it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Number => "Number",
            Self::Date => "Date",
            Self::Check => "Check",
            Self::Url => "URL",
            Self::Select => "Select",
            Self::Article => "Article",
        }
    }

    /// The wire name — what the tools take and hand back.
    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Date => "date",
            Self::Check => "check",
            Self::Url => "url",
            Self::Select => "select",
            Self::Article => "article",
        }
    }

    /// The declared type written into `CREATE TABLE`. `DATE` and `BOOLEAN` both
    /// take NUMERIC affinity, which is exactly right: a day is unix seconds and
    /// a checkbox is 0 or 1.
    pub fn sql(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::Number => "NUMERIC",
            Self::Date => "DATE",
            Self::Check => "BOOLEAN",
            Self::Url => "URL TEXT",
            Self::Select => "CHOICE TEXT",
            Self::Article => "ARTICLE TEXT",
        }
    }
}

impl ColType {
    /// `value` as a cell of this type holds it: text the type reads parsed into
    /// it, and blank text as no value. A number is a number; a day is unix
    /// seconds, from seconds or `YYYY-MM-DD` (midnight UTC) or an RFC 3339
    /// time; a check is a boolean, from `true`/`false`, `yes`/`no` or `1`/`0`.
    /// Text, URL, select and article cells keep text as written.
    pub fn value(self, value: &serde_json::Value) -> Result<serde_json::Value, String> {
        use serde_json::Value;
        let text = match value {
            Value::String(text) if text.trim().is_empty() => return Ok(Value::Null),
            Value::String(text) => text.trim(),
            Value::Null => return Ok(Value::Null),
            other => {
                return match (self, other) {
                    (Self::Number | Self::Date, Value::Number(_))
                    | (Self::Check, Value::Bool(_)) => Ok(other.clone()),
                    (Self::Check, Value::Number(number)) => match number.as_i64() {
                        Some(0) => Ok(Value::Bool(false)),
                        Some(1) => Ok(Value::Bool(true)),
                        _ => Err(format!("{number} is not a check")),
                    },
                    (Self::Text | Self::Url | Self::Select | Self::Article, _) => {
                        Ok(Value::String(other.to_string()))
                    }
                    _ => Err(format!("{other} is not a {}", self.name())),
                };
            }
        };
        match self {
            Self::Text | Self::Url | Self::Select | Self::Article => Ok(value.clone()),
            Self::Number => text
                .parse::<i64>()
                .ok()
                .map(serde_json::Number::from)
                .or_else(|| {
                    text.parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                })
                .map(Value::Number)
                .ok_or_else(|| format!("“{text}” is not a number")),
            Self::Date => text
                .parse::<i64>()
                .ok()
                .or_else(|| {
                    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
                        .ok()
                        .and_then(|date| date.and_hms_opt(0, 0, 0))
                        .map(|date| date.and_utc().timestamp())
                })
                .or_else(|| {
                    chrono::DateTime::parse_from_rfc3339(text)
                        .ok()
                        .map(|time| time.timestamp())
                })
                .map(Value::from)
                .ok_or_else(|| format!("“{text}” is not a date: write it as YYYY-MM-DD")),
            Self::Check => match text.to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" => Ok(Value::Bool(true)),
                "false" | "no" | "0" => Ok(Value::Bool(false)),
                _ => Err(format!("“{text}” is not a check: write true or false")),
            },
        }
    }
}

/// Reading the catalog back. Total rather than fallible, because the catalog is
/// not our enum: a table made outside these tools may declare anything, and a
/// column we cannot name is still a column the person can read.
impl From<&str> for ColType {
    fn from(declared: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|kind| declared.eq_ignore_ascii_case(kind.sql()))
            .unwrap_or(Self::Text)
    }
}

/// A column's name is its SQL identifier — quoted everywhere, so it stays free
/// text the way a spreadsheet header is. Only tables carry a key, because only
/// a table is addressed in prose after it is renamed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ColType,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnDisplay {
    pub position: Option<usize>,
    pub width: Option<u32>,
    pub select_options: Vec<String>,
    pub wrap: bool,
    pub decimal_places: Option<u8>,
    pub date_format: Option<DateFormat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    Iso,
    Long,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColumnFormat {
    Wrap(bool),
    DecimalPlaces(Option<u8>),
    Date(Option<DateFormat>),
}

impl ColumnFormat {
    pub fn apply(self, kind: ColType, display: &mut ColumnDisplay) -> anyhow::Result<()> {
        match (self, kind) {
            (Self::Wrap(wrap), ColType::Text) => display.wrap = wrap,
            (Self::DecimalPlaces(places), ColType::Number)
                if places.is_none_or(|places| places <= MAX_DECIMAL_PLACES) =>
            {
                display.decimal_places = places;
            }
            (Self::Date(format), ColType::Date) => display.date_format = format,
            _ => anyhow::bail!("this format is unavailable for the column"),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnLayout {
    pub settings: BTreeMap<String, ColumnDisplay>,
}

impl ColumnLayout {
    pub fn order(&self, columns: &[Column]) -> Vec<usize> {
        let mut order: Vec<_> = (0..columns.len()).collect();
        order.sort_by_key(|&ix| {
            self.settings
                .get(&columns[ix].name)
                .and_then(|display| display.position)
                .unwrap_or(usize::MAX)
        });
        order
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub number: Option<u64>,
    /// What `FROM` takes.
    pub key: String,
    pub name: String,
    pub columns: Vec<Column>,
    pub column_layout: ColumnLayout,
    pub rows: i64,
    pub created_at: i64,
    /// When it was last written in, once it has been — what the list is
    /// ordered on, with [`Table::created_at`] standing in until then.
    pub updated_at: Option<i64>,
    /// Put away: listed under the divider rather than dropped.
    pub archived: bool,
    /// The agent that made it, by the name `settings.toml` gives it.
    pub author: Option<String>,
    /// Its sheets, in order. The one stored under [`Table::key`] is the one
    /// `columns`, `column_layout` and `rows` describe. Empty for a sheet read
    /// by its own key.
    #[serde(default)]
    pub sheets: Vec<Sheet>,
}

/// One sheet of a table: its own columns and rows, stored as a table of its
/// own under `key`. `id` is given when it is made and never changes; `name`
/// is unique within the table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sheet {
    pub id: u32,
    pub name: String,
    /// What `FROM` takes.
    pub key: String,
    pub columns: Vec<Column>,
    pub column_layout: ColumnLayout,
    pub rows: i64,
}

impl Table {
    /// The sheet `sheet` names, by its id or its name, or the first.
    pub fn sheet(&self, sheet: Option<&str>) -> Option<&Sheet> {
        let Some(sheet) = sheet.map(str::trim) else {
            return self.sheets.first();
        };
        self.sheets
            .iter()
            .find(|held| sheet.parse() == Ok(held.id))
            .or_else(|| {
                self.sheets
                    .iter()
                    .find(|held| held.name.eq_ignore_ascii_case(sheet))
            })
    }
}

impl Table {
    /// [`Table::created_at`] in the milliseconds every other stamp is kept in.
    pub fn created_ms(&self) -> u128 {
        seconds_to_ms(self.created_at)
    }

    /// When it was last written in, or made, in milliseconds.
    pub fn touched_ms(&self) -> u128 {
        seconds_to_ms(self.updated_at.unwrap_or(self.created_at))
    }
}

fn seconds_to_ms(seconds: i64) -> u128 {
    seconds.max(0) as u128 * 1000
}

/// `ident` as an SQL identifier: in double quotes, its own doubled.
pub fn quote(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}
