//! Agent tools for project tables.

use crate::{
    rail,
    tool::{Answer, Arg, Args, Outcome, Tool, Trouble},
    tools::{self, PROJECT},
};
use artifact::{
    kind::Kind,
    reference,
    table::{ColType, Column, Sheet, Table, rows::Edit},
};
use protocol::{
    table::Sort,
    tables::{Request, Response},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::path::PathBuf;

const MAX_ROWS: i64 = 1000;
/// What a table or a page carries for a window, left out of the answers.
const WINDOW_ONLY: [&str; 2] = ["column_layout", "revision"];
const TABLE: Arg = Arg {
    name: "table",
    about: "The table: its project reference (#12, or #12/2 for its sheet 2), SQL key, or display name.",
};
const SHEET: Arg = Arg {
    name: "sheet",
    about: "The sheet, by its id or its name; default the table's first.",
};
const RANGE: Arg = Arg {
    name: "range",
    about: "Cells by letter and number in the sheet's own order, as the table shows them: B7, B2:D10, C:C, or 3:5. A reference's !B2:D10 names one too.",
};
const VALUES: Arg = Arg {
    name: "values",
    about: "With range: rows of cell values in the range's shape; null clears a cell.",
};
const SHEET_NAME: Arg = Arg {
    name: "name",
    about: "The sheet's name; omitted to name it Sheet and its number.",
};
const NAME: Arg = Arg {
    name: "name",
    about: "The display name.",
};
const KEY: Arg = Arg {
    name: "key",
    about: "The SQL identifier; omitted when creating to derive one from the name.",
};
const COLUMNS: Arg = Arg {
    name: "columns",
    about: "Columns as objects with name and type. Date values are Unix seconds, check values are booleans, and URL values are text.",
};
const COLUMN: Arg = Arg {
    name: "column",
    about: "The column name.",
};
const TYPE: Arg = Arg {
    name: "type",
    about: "The column type. An article column's cells each hold one article's reference, such as #12.",
};
const RENAME: Arg = Arg {
    name: "rename",
    about: "The new column name.",
};
const ROWS: Arg = Arg {
    name: "rows",
    about: "Rows as objects mapping column names to cell values.",
};
const EDITS: Arg = Arg {
    name: "edits",
    about: "Cell edits as objects with rowid, column, and value; null clears a cell.",
};
const ROWIDS: Arg = Arg {
    name: "rowids",
    about: "The row identities returned by table_read or table_insert.",
};
const LIMIT: Arg = Arg {
    name: "limit",
    about: "Rows per page, from 1 to 1000; default 200.",
};
const OFFSET: Arg = Arg {
    name: "offset",
    about: "Rows to skip; default 0.",
};
const SORT: Arg = Arg {
    name: "sort",
    about: "Column to sort by.",
};
const DESC: Arg = Arg {
    name: "descending",
    about: "Sort descending; default false.",
};
const SQL: Arg = Arg {
    name: "sql",
    about: "One read-only SELECT statement using table keys, with rowid selected when row identities are needed. Returns at most 1000 rows.",
};

pub static TOOLS: [Tool; 14] = [
    Tool {
        name: "table_list",
        description: "List project tables with their keys, columns, row counts, references, and sheets.",
        writes: false,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT], &[]),
        call: list,
    },
    Tool {
        name: "table_create",
        description: "Create a project table with typed columns.",
        writes: true,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, NAME, COLUMNS], &[KEY]),
        call: create,
    },
    Tool {
        name: "table_read",
        description: "Read a page of one sheet's rows, including stable row identities and the total row count, and the table's sheets with their ids, names, and SQL keys.",
        writes: false,
        deletes: false,
        schema: |bound| {
            schema(
                bound,
                &[PROJECT, TABLE],
                &[SHEET, LIMIT, OFFSET, SORT, DESC],
            )
        },
        call: read,
    },
    Tool {
        name: "table_query",
        description: "Query project tables with read-only SQL, a sheet by its SQL key; returns at most 1000 rows.",
        writes: false,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, SQL], &[]),
        call: query,
    },
    Tool {
        name: "table_rename",
        description: "Change a table display name without changing its SQL key.",
        writes: true,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, TABLE, NAME], &[]),
        call: rename,
    },
    Tool {
        name: "table_write_column",
        description: "Add, rename, or retype a column.",
        writes: true,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, TABLE, COLUMN], &[SHEET, TYPE, RENAME]),
        call: write_column,
    },
    Tool {
        name: "table_insert",
        description: "Insert rows into a table and return their row identities.",
        writes: true,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, TABLE, ROWS], &[SHEET]),
        call: insert,
    },
    Tool {
        name: "table_write_cells",
        description: "Update table cells in one transaction: by row identity with edits, or a range's cells with values.",
        writes: true,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, TABLE], &[SHEET, EDITS, RANGE, VALUES]),
        call: write_cells,
    },
    Tool {
        name: "table_delete_rows",
        description: "Permanently delete table rows by row identity.",
        writes: true,
        deletes: true,
        schema: |bound| schema(bound, &[PROJECT, TABLE, ROWIDS], &[SHEET]),
        call: delete_rows,
    },
    Tool {
        name: "table_delete_column",
        description: "Permanently delete a column and its values.",
        writes: true,
        deletes: true,
        schema: |bound| schema(bound, &[PROJECT, TABLE, COLUMN], &[SHEET]),
        call: delete_column,
    },
    Tool {
        name: "table_add_sheet",
        description: "Add a sheet to a table, last, with one text column; returns the table with its sheets.",
        writes: true,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, TABLE], &[SHEET_NAME]),
        call: add_sheet,
    },
    Tool {
        name: "table_rename_sheet",
        description: "Rename a sheet; its id and SQL key stay.",
        writes: true,
        deletes: false,
        schema: |bound| schema(bound, &[PROJECT, TABLE, SHEET, NAME], &[]),
        call: rename_sheet,
    },
    Tool {
        name: "table_delete_sheet",
        description: "Permanently delete a sheet and its rows; a table keeps one sheet at least.",
        writes: true,
        deletes: true,
        schema: |bound| schema(bound, &[PROJECT, TABLE, SHEET], &[]),
        call: delete_sheet,
    },
    Tool {
        name: "table_delete",
        description: "Permanently delete a table and all its rows.",
        writes: true,
        deletes: true,
        schema: |bound| schema(bound, &[PROJECT, TABLE], &[]),
        call: remove,
    },
];

fn schema(bound: bool, required: &[Arg], optional: &[Arg]) -> Value {
    let mut schema = tools::fields(bound, required);
    let types = ColType::ALL.map(ColType::name);
    for arg in optional {
        schema["properties"][arg.name] = json!({"type": "string", "description": arg.about});
        if arg.name == TYPE.name {
            schema["properties"][arg.name]["enum"] = json!(types);
        }
    }
    for arg in required.iter().chain(optional) {
        let kind = match arg.name {
            "columns" | "rows" | "edits" | "rowids" | "values" => "array",
            "limit" | "offset" => "integer",
            "descending" => "boolean",
            _ => continue,
        };
        schema["properties"][arg.name]["type"] = json!(kind);
        if kind == "array" {
            schema["properties"][arg.name]["items"] = match arg.name {
                "columns" => {
                    json!({"type":"object","properties":{"name":{"type":"string"},"type":{"type":"string","enum":types}},"required":["name","type"]})
                }
                "edits" => {
                    json!({"type":"object","properties":{"rowid":{"type":"integer"},"column":{"type":"string"},"value":{}},"required":["rowid","column","value"]})
                }
                "rowids" => json!({"type":"integer"}),
                "values" => {
                    json!({"type":"array","items":{"type":["string","number","boolean","null"]}})
                }
                _ => {
                    json!({"type":"object","additionalProperties":{"type":["string","number","boolean","null"]}})
                }
            };
        }
    }
    schema
}

fn decode<T: DeserializeOwned>(args: &Args<'_>, arg: Arg) -> Result<T, Trouble> {
    let value = args
        .value(arg)
        .ok_or_else(|| Trouble::Invalid(format!("{} is required", arg.name)))?;
    serde_json::from_value(value.clone())
        .map_err(|e| Trouble::Invalid(format!("{}: {e}", arg.name)))
}

/// What the runtime answers `request` with, as `pick` reads it.
fn ask<T>(
    request: Request,
    pick: impl FnOnce(Response) -> Option<Result<T, String>>,
) -> Result<T, Trouble> {
    pick(rail::table(request)?)
        .unwrap_or_else(|| Err("the cydonia runtime answered another call".to_owned()))
        .map_err(Trouble::Refused)
}

fn answer(value: impl Serialize) -> Outcome {
    let mut value = serde_json::to_value(value).map_err(|e| Trouble::Refused(e.to_string()))?;
    let held = match &mut value {
        Value::Array(items) => items.iter_mut().collect(),
        value => vec![value],
    };
    for held in held {
        if let Value::Object(fields) = held {
            for field in WINDOW_ONLY {
                fields.remove(field);
            }
            if let Some(Value::Array(sheets)) = fields.get_mut("sheets") {
                for sheet in sheets.iter_mut().filter_map(Value::as_object_mut) {
                    for field in WINDOW_ONLY {
                        sheet.remove(field);
                    }
                }
            }
        }
    }
    Ok(Answer::said(serde_json::to_string_pretty(&value).unwrap_or_default()).with(value))
}

/// What a call's reference names after the table: a sheet, a range.
type Part = (Option<String>, Option<String>);

/// The project a call is in, the table it names, and the sheet and the range
/// its reference names.
fn at(args: &Args<'_>) -> Result<(PathBuf, Option<String>, Part), Trouble> {
    if let Some(named) = args.maybe(TABLE)
        && reference::parse(named).is_some()
    {
        let (project, number, within) = tools::entry_of(args, named)?;
        let entry = tools::entry_numbered(&project, number, named)?;
        reference::fits(named, entry.kind, within)?;
        if entry.kind != Kind::Table {
            return Err(Trouble::Invalid(format!("{named} is not a table")));
        }
        let part = match within {
            Some(reference::Within::Sheet { id, range }) => (
                id.map(|id| id.to_string()),
                range.map(|range| range.to_string()),
            ),
            _ => (None, None),
        };
        return Ok((project, Some(entry.id), part));
    }
    Ok((
        tools::root(args)?.to_path_buf(),
        args.maybe(TABLE).map(str::to_owned),
        (None, None),
    ))
}

/// The project and the table a call names.
fn named(args: &Args<'_>) -> Result<(PathBuf, String), Trouble> {
    let (project, table, _) = at(args)?;
    let table = table.ok_or_else(|| Trouble::Invalid("table is required".into()))?;
    Ok((project, table))
}

/// The table a call names as it stands, the sheet it names: by `sheet`, by
/// its reference, or the first; and the range it names: by `range`, or by its
/// reference.
fn sheeted(args: &Args<'_>) -> Result<(PathBuf, Table, Sheet, Option<String>), Trouble> {
    let (project, table, (within, range)) = at(args)?;
    let range = args.maybe(RANGE).map(str::to_owned).or(range);
    let table = table.ok_or_else(|| Trouble::Invalid("table is required".into()))?;
    let record = ask(
        Request::read_table {
            project: project.clone(),
            table: table.clone(),
        },
        |response| match response {
            Response::read_table(table) => Some(table),
            _ => None,
        },
    )?;
    let sheet = args.maybe(SHEET).map(str::to_owned).or(within);
    let held = record.sheet(sheet.as_deref()).cloned().ok_or_else(|| {
        Trouble::Invalid(format!(
            "{table} has no sheet {}",
            sheet.unwrap_or_default()
        ))
    })?;
    Ok((project, record, held, range))
}

/// The project and the key the sheet a call names is stored under.
fn stored(args: &Args<'_>) -> Result<(PathBuf, String), Trouble> {
    let (project, _, sheet, _) = sheeted(args)?;
    Ok((project, sheet.key))
}

/// Each sheet of `table` as an answer lists it.
fn sheets(table: &Table) -> Value {
    table
        .sheets
        .iter()
        .map(|sheet| json!({"id": sheet.id, "name": sheet.name, "key": sheet.key}))
        .collect()
}

fn list(args: Args<'_>) -> Outcome {
    let (project, _, _) = at(&args)?;
    answer(ask(
        Request::list_tables { project },
        |response| match response {
            Response::list_tables(tables) => Some(tables),
            _ => None,
        },
    )?)
}

fn create(args: Args<'_>) -> Outcome {
    let name = args.text(NAME)?.to_owned();
    let columns: Vec<Column> = decode(&args, COLUMNS)?;
    let (project, _, _) = at(&args)?;
    let request = Request::create_table {
        project,
        name,
        key: args.maybe(KEY).map(str::to_owned),
        columns,
    };
    answer(ask(request, |response| match response {
        Response::create_table(table) => Some(table),
        _ => None,
    })?)
}

fn read(args: Args<'_>) -> Outcome {
    let limit = args
        .value(LIMIT)
        .map(|_| decode::<i64>(&args, LIMIT))
        .transpose()?
        .unwrap_or(200);
    let offset = args
        .value(OFFSET)
        .map(|_| decode::<i64>(&args, OFFSET))
        .transpose()?
        .unwrap_or(0);
    if !(1..=MAX_ROWS).contains(&limit) || offset < 0 {
        return Err(Trouble::Invalid(
            "limit must be 1..1000 and offset must be nonnegative".into(),
        ));
    }
    let descending = args.boolean(DESC, false)?;
    let (project, record, sheet, range) = sheeted(&args)?;
    let page = match range {
        Some(range) => ask(
            Request::read_range {
                project,
                table: sheet.key.clone(),
                range,
                limit: MAX_ROWS,
            },
            |response| match response {
                Response::read_range(page) => Some(page),
                _ => None,
            },
        )?,
        None => ask(
            Request::page {
                project,
                table: sheet.key.clone(),
                sort: args.maybe(SORT).map(|column| Sort {
                    column: column.to_owned(),
                    descending,
                }),
                offset,
                limit,
            },
            |response| match response {
                Response::page(page) => Some(page),
                _ => None,
            },
        )?,
    };
    let mut value = serde_json::to_value(page).map_err(|e| Trouble::Refused(e.to_string()))?;
    value["name"] = json!(record.name);
    value["sheet"] = json!({"id": sheet.id, "name": sheet.name});
    value["sheets"] = sheets(&record);
    answer(value)
}

fn query(args: Args<'_>) -> Outcome {
    let sql = args.text(SQL)?.trim().trim_end_matches(';');
    let (project, _, _) = at(&args)?;
    let request = Request::query {
        project,
        sql: format!("SELECT * FROM ({sql}) LIMIT {MAX_ROWS}"),
    };
    answer(ask(request, |response| match response {
        Response::query(rows) => Some(rows),
        _ => None,
    })?)
}

fn rename(args: Args<'_>) -> Outcome {
    let (project, table) = named(&args)?;
    let name = args.text(NAME)?.to_owned();
    let request = Request::rename_table {
        project,
        table,
        name,
    };
    answer(ask(request, |response| match response {
        Response::rename_table(table) => Some(table),
        _ => None,
    })?)
}

fn write_column(args: Args<'_>) -> Outcome {
    let kind: Option<ColType> = args.value(TYPE).map(|_| decode(&args, TYPE)).transpose()?;
    let (project, table) = stored(&args)?;
    let request = Request::write_column {
        project,
        table,
        column: args.text(COLUMN)?.to_owned(),
        kind,
        rename: args.maybe(RENAME).map(str::to_owned),
    };
    answer(ask(request, |response| match response {
        Response::write_column(columns) => Some(columns),
        _ => None,
    })?)
}

fn insert(args: Args<'_>) -> Outcome {
    let rows: Vec<Map<String, Value>> = decode(&args, ROWS)?;
    let (project, table) = stored(&args)?;
    let ids = ask(
        Request::insert_rows {
            project,
            table,
            rows,
        },
        |response| match response {
            Response::insert_rows(ids) => Some(ids),
            _ => None,
        },
    )?;
    answer(json!({"rowids":ids}))
}

fn write_cells(args: Args<'_>) -> Outcome {
    let (project, _, sheet, range) = sheeted(&args)?;
    if let Some(range) = range {
        let values: Vec<Vec<Value>> = decode(&args, VALUES)?;
        let updated = values.iter().map(Vec::len).sum::<usize>();
        let request = Request::write_range {
            project,
            table: sheet.key,
            range,
            values,
        };
        ask(request, |response| match response {
            Response::write_range(done) => Some(done),
            _ => None,
        })?;
        return answer(json!({"updated": updated}));
    }
    let edits: Vec<Edit> = decode(&args, EDITS)?;
    let updated = edits.len();
    let table = sheet.key;
    let request = Request::write_cells {
        project,
        table,
        edits,
        revision: None,
    };
    ask(request, |response| match response {
        Response::write_cells(done) => Some(done),
        _ => None,
    })?;
    answer(json!({"updated": updated}))
}

fn delete_rows(args: Args<'_>) -> Outcome {
    let rowids: Vec<i64> = decode(&args, ROWIDS)?;
    let deleted = rowids.len();
    let (project, table) = stored(&args)?;
    let request = Request::delete_rows {
        project,
        table,
        rowids,
    };
    ask(request, |response| match response {
        Response::delete_rows(done) => Some(done),
        _ => None,
    })?;
    answer(json!({"deleted":deleted}))
}

fn delete_column(args: Args<'_>) -> Outcome {
    let (project, table) = stored(&args)?;
    let request = Request::delete_column {
        project,
        table,
        column: args.text(COLUMN)?.to_owned(),
    };
    answer(ask(request, |response| match response {
        Response::delete_column(columns) => Some(columns),
        _ => None,
    })?)
}

fn remove(args: Args<'_>) -> Outcome {
    let (project, table) = named(&args)?;
    let key = ask(
        Request::remove_table { project, table },
        |response| match response {
            Response::remove_table(key) => Some(key),
            _ => None,
        },
    )?;
    answer(json!({"deleted":key}))
}

fn add_sheet(args: Args<'_>) -> Outcome {
    let (project, table) = named(&args)?;
    let request = Request::add_sheet {
        project,
        table,
        name: args.maybe(SHEET_NAME).map(str::to_owned),
    };
    answer(ask(request, |response| match response {
        Response::add_sheet(table) => Some(table),
        _ => None,
    })?)
}

fn rename_sheet(args: Args<'_>) -> Outcome {
    let (project, record, sheet, _) = sheeted(&args)?;
    let request = Request::rename_sheet {
        project,
        table: record.key,
        sheet: sheet.id.to_string(),
        name: args.text(NAME)?.to_owned(),
    };
    answer(ask(request, |response| match response {
        Response::rename_sheet(table) => Some(table),
        _ => None,
    })?)
}

fn delete_sheet(args: Args<'_>) -> Outcome {
    let (project, record, sheet, _) = sheeted(&args)?;
    let request = Request::delete_sheet {
        project,
        table: record.key,
        sheet: sheet.id.to_string(),
    };
    answer(ask(request, |response| match response {
        Response::delete_sheet(table) => Some(table),
        _ => None,
    })?)
}
