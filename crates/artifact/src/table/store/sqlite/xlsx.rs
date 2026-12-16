//! A table as an Excel workbook: a worksheet for each of its sheets.

use crate::table::{ColType, ColumnDisplay, DateFormat, store::Data};
use anyhow::Result;
use rust_xlsxwriter::{DataValidation, ExcelDateTime, Format, Url, Workbook};
use serde_json::Value;
use std::path::Path;

/// Characters a sheet's name may not hold, and its longest length.
const SHEET_FORBIDDEN: [char; 7] = ['[', ']', ':', '*', '?', '/', '\\'];
const SHEET_LONGEST: usize = 31;

/// Pixels to one unit of a column's width, which Excel counts in characters.
const PIXELS_PER_CHARACTER: f64 = 7.;

impl Data {
    /// Write `table` to `to` as an `.xlsx`: a worksheet for each sheet, in
    /// order and under its name, each with a bold frozen header of the column
    /// names, the columns in their saved order and widths, and the rows in
    /// the table's own order; the sheet `table` names in `sort`'s. Each cell
    /// keeps its type: a number with the column's decimal places, a date as a
    /// date, a check as TRUE or FALSE, a URL as a link, a choice as its text
    /// with the column's options offered.
    pub fn export_xlsx(
        &self,
        table: &str,
        sort: Option<&str>,
        desc: bool,
        to: &Path,
    ) -> Result<()> {
        let named = self.resolve(table)?;
        let record = self.table(&self.book(&named)?)?;
        let mut workbook = Workbook::new();
        let mut names: Vec<String> = Vec::new();
        for held in &record.sheets {
            let sort = sort.filter(|_| held.key == named);
            let page = self.read(&held.key, sort, desc, held.rows.max(1), 0)?;
            let order = held.column_layout.order(&page.columns);
            let mut name = sheet_name(&held.name);
            for n in 2.. {
                if !names.iter().any(|taken| taken.eq_ignore_ascii_case(&name)) {
                    break;
                }
                let suffix = format!(" ({n})");
                let kept: String = sheet_name(&held.name)
                    .chars()
                    .take(SHEET_LONGEST - suffix.len())
                    .collect();
                name = format!("{kept}{suffix}");
            }
            names.push(name.clone());
            let sheet = workbook.add_worksheet();
            sheet.set_name(name)?;
            let header = Format::new().set_bold();
            let last = u32::try_from(page.rows.len())?;
            for (at, &ix) in order.iter().enumerate() {
                let at = u16::try_from(at)?;
                let column = &page.columns[ix];
                let display = held
                    .column_layout
                    .settings
                    .get(&column.name)
                    .cloned()
                    .unwrap_or_default();
                sheet.write_string_with_format(0, at, &column.name, &header)?;
                if let Some(width) = display.width {
                    sheet.set_column_width(at, f64::from(width) / PIXELS_PER_CHARACTER)?;
                }
                let format = cell_format(column.kind, &display);
                for (row, cells) in page.rows.iter().enumerate() {
                    let row = u32::try_from(row)? + 1;
                    write(sheet, row, at, column.kind, &cells.cells[ix], &format)?;
                }
                if column.kind == ColType::Select && !display.select_options.is_empty() && last > 0
                {
                    // Excel refuses a list longer than it can hold; the cells
                    // keep their text either way.
                    if let Ok(list) =
                        DataValidation::new().allow_list_strings(&display.select_options)
                    {
                        sheet.add_data_validation(1, at, last, at, &list)?;
                    }
                }
            }
            sheet.set_freeze_panes(1, 0)?;
        }
        workbook.save(to)?;
        Ok(())
    }
}

/// How a column's cells are drawn in the sheet.
fn cell_format(kind: ColType, display: &ColumnDisplay) -> Format {
    match kind {
        ColType::Number => match display.decimal_places {
            Some(0) => Format::new().set_num_format("0"),
            Some(places) => {
                Format::new().set_num_format(format!("0.{}", "0".repeat(usize::from(places))))
            }
            None => Format::new(),
        },
        ColType::Date => Format::new().set_num_format(match display.date_format {
            Some(DateFormat::Long) => "mmmm d, yyyy",
            Some(DateFormat::Iso) | None => "yyyy-mm-dd",
        }),
        ColType::Text if display.wrap => Format::new().set_text_wrap(),
        _ => Format::new(),
    }
}

/// One cell, as its column's type writes it. An empty cell is left empty.
fn write(
    sheet: &mut rust_xlsxwriter::Worksheet,
    row: u32,
    at: u16,
    kind: ColType,
    value: &Value,
    format: &Format,
) -> Result<()> {
    let text = match value {
        Value::Null => return Ok(()),
        Value::String(text) if text.is_empty() => return Ok(()),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let number = value.as_f64().or_else(|| text.trim().parse::<f64>().ok());
    match (kind, number) {
        (ColType::Number, Some(number)) => {
            sheet.write_number_with_format(row, at, number, format)?;
        }
        (ColType::Date, Some(seconds)) => {
            let date = ExcelDateTime::from_timestamp(seconds as i64)?;
            sheet.write_datetime_with_format(row, at, &date, format)?;
        }
        (ColType::Check, _) => {
            let on = number.is_some_and(|number| number != 0.) || text.eq_ignore_ascii_case("true");
            sheet.write_boolean(row, at, on)?;
        }
        (ColType::Url, _) if text.contains("://") => {
            if sheet.write_url(row, at, Url::new(&text)).is_err() {
                sheet.write_string(row, at, &text)?;
            }
        }
        _ => {
            sheet.write_string_with_format(row, at, &text, format)?;
        }
    }
    Ok(())
}

/// `name` as a sheet's name: without what Excel refuses in one, at most
/// [`SHEET_LONGEST`] characters, and never empty.
fn sheet_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !SHEET_FORBIDDEN.contains(c))
        .take(SHEET_LONGEST)
        .collect();
    let name = name.trim().trim_matches('\'').to_owned();
    match name.is_empty() {
        true => "Sheet1".to_owned(),
        false => name,
    }
}
