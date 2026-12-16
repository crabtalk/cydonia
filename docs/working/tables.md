---
title: Tables
description: Structured records you edit like a spreadsheet, and agents read and write with SQL.
---

A table is rows under typed columns. **File › New Table** makes one. Tables are
off until you turn on `tables` in [Features](../general/features.md). A
project's tables are kept in one SQLite database, `.cydonia/data.db`.

## Columns

| Type | Holds |
| --- | --- |
| `text` | Text; **Wrap text** lets a long value run onto more lines |
| `number` | A number, shown at the **Decimal places** you set |
| `date` | A date, shown as `YYYY-MM-DD` or `Month D, YYYY` |
| `check` | A tick box |
| `url` | A web address you can click |
| `select` | One of the choices you set with **Edit options** |

A table is laid out as a sheet: letters over its columns, numbers beside its
rows, and empty columns and rows past its own. Name the first empty column to
add a column, and type into the first empty row to add a row.

A column's header opens its menu: rename it, change its type, sort by it or
clear the sort, or delete it. Changing a column's type keeps its values. A
column's letter selects the column and a row's number selects the row;
right-click either for its menu, or drag it to move it. Drag the edge right of a
column's letter to resize the column, or press it twice to fit the column to
its values. Column order, widths and row order are kept with the table. The
letters, headers and numbers stay in view while you scroll.

## Sheets

A table holds one sheet or more, listed in the bar under the grid. **+** adds a
sheet; press a sheet to show it, press it twice to rename it, and drag it to
move it. A sheet's menu, on a right-click, renames, duplicates or deletes it, or
copies its link: `#12/2` names sheet 2 of table #12, and keeps naming it when
the sheet is renamed or moved. While the table is unsorted, a row's menu copies
a link to the cells selected, or to the row, such as `#12/2!B2:D10`; opening it
shows the sheet in its own order with those cells selected. Such a link names
cells by where they stand, so it names others once rows or columns move. A table
keeps one sheet at least. Each pane shows the sheet you chose in it.

## Editing

Enter edits the selected cell, and Enter again saves it; Esc puts the edit
away. The arrow keys and Tab move between cells, and Shift with an arrow
extends the selection, as does dragging over cells. Shift-Space selects the
selected cell's row and Ctrl-Space its column. Shift with a press on a row's
number or a column's letter extends the selection over whole rows or columns,
and Shift with an arrow keeps them whole. With several rows selected, a row's
menu deletes them all.

⌘C copies the selected cells and ⌘V pastes a block of them in from the
selected cell; ⌘Z takes back a paste. A block that does not fit in the table is
refused.

## Exporting

**Export as XLSX** in a table's menu writes it as a workbook for Excel, Numbers
or Google Sheets: a worksheet for each sheet, in order and under its name, its
header row bold and frozen, the columns in their order and widths, and the rows
in their own order, the sheet on screen's in the order it is sorted in. Each cell keeps its type: a number with the column's decimal
places, a date as a date, a checkbox as TRUE or FALSE, a URL as a link, and a
choice as its text with the column's options to pick from.

## Agents

Agents work tables through the `table_*` tools: list and create them, add,
rename, retype or delete columns, insert rows and write cells by row id, and
query any of the project's tables with read-only SQL — see
[MCP](../agents/mcp.md). Deleting a table, a column or rows needs the MCP
server's `delete` switch. `project_read_entry` on a table answers its first 200
rows and the total. Tables carry no labels.
