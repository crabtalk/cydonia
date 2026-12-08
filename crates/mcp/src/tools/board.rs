//! The tools an agent works a board through.
//!
//! Every one is a call on the runtime's boards, `protocol::boards`, with
//! addressing in front of it and a rendering behind, run through
//! [`rail::boards`]: the window makes the same calls.
//!
//! Every tool takes the project it is about, as the path of the directory the
//! work lives in — there is one server for the whole app and no notion in it of
//! which project is in front, so the call says.
//!
//! Addressing inside one is what a person would say out loud — a key, a handle,
//! a column name — because what the model is holding came out of a conversation
//! and not out of a file. Ids work everywhere a name does, for the caller that
//! kept one.
//!
//! A refusal always says what *is* there. A model that guessed the name wrong
//! can then fix it without spending a second call finding out, which is the
//! difference between a tool that costs one turn and one that costs three.

use crate::{
    rail,
    tool::{Answer, Arg, Args, Outcome, Tool, Trouble},
    tools::{HITS, PROJECT, QUERY, fields, many, on_the_rail, root},
};
use artifact::{
    archive::Archived,
    board::{
        Board, Card, Column,
        blocking::{self, Counterpart, Found, Place, Shelf},
    },
    error::Error,
    reference::{self, Reference, Target},
    search::{self, Block, Query, Searchable},
};
use protocol::boards::Handler;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc,
};

/// How many cards `board_read` answers per column.
const PAGE: usize = 50;

const BOARD: Arg = Arg {
    name: "board",
    about: "The board: its project reference (#12), key (ROAD), name, or storage id.",
};
/// The same argument where several are taken at once, the way [`CARDS`] stands
/// beside [`CARD`].
const BOARDS: Arg = Arg {
    name: "board",
    about: "The board, or several: each its project reference (#12), key, name or id.",
};
/// What [`search`] looks for, across every open project rather than in one.
const SOUGHT: Arg = Arg {
    name: "board",
    about: "The board, or several: each its key (ROAD), a card handle on it (ROAD-12), or its name.",
};
/// Which way the switch goes — the same wording `article::ARCHIVED` carries,
/// because it is the same act on the other surface.
const ARCHIVED: Arg = Arg {
    name: "archived",
    about: "true to put it away, false to bring it back. Left out, it is put away.",
};
const CARD: Arg = Arg {
    name: "card",
    about: "The card: its handle (ROAD-12), or its id.",
};
/// The same argument where several are taken at once — one card, or a list of
/// them. A second const rather than a flag on [`CARD`]: the line a client reads
/// is the whole of how it learns a list is allowed here.
const CARDS: Arg = Arg {
    name: "card",
    about: "The card, or several: each its handle (ROAD-12) or its id. They may be on different boards.",
};
const COLUMN: Arg = Arg {
    name: "column",
    about: "The column: its name, or its id.",
};
const ONE_COLUMN: Arg = Arg {
    name: "column",
    about: "Read only this column, by name or id. Left out, every column is read.",
};
const AFTER: Arg = Arg {
    name: "after",
    about: "Read the cards after this one in its column, by handle (ROAD-12) or id: the next page of a column that answered more.",
};
/// The same argument where several are taken at once. A second const rather
/// than a flag on [`COLUMN`], the way [`CARDS`] stands beside [`CARD`].
const COLUMNS: Arg = Arg {
    name: "column",
    about: "The column, or several: each its name or its id.",
};
/// Where a move takes the card. Their own arguments rather than [`BOARD`] and
/// [`PROJECT`], which are where it is now.
const TO_BOARD: Arg = Arg {
    name: "to_board",
    about: "The board to move it to, by reference (#12), key, name or id. Left out, it stays on the board it is on.",
};
const TO_PROJECT: Arg = Arg {
    name: "to_project",
    about: "The project that board is in, as a directory path, which must be one cydonia has open. Left out, it is this project. Requires to_board.",
};

const BUSY: Arg = Arg {
    name: "busy",
    about: "true while working on them, false to take the tag off.",
};
const BLOCKERS: Arg = Arg {
    name: "blocked_by",
    about: "The cards it waits on, each its handle (ROAD-12), foo#ROAD-12 for a card in the open project foo, or its id. Replaces the list; an empty list clears it.",
};

const BEFORE_COLUMN: Arg = Arg {
    name: "before",
    about: "The column to put it in front of, by name or id. Left out, it goes to the right-hand end.",
};

/// The two `text` arguments and the two `name` ones carry the same key and a
/// different line: what a card says when it is made is not what it should say
/// now. A const each, so the tool that takes one names the one it takes.
const TEXT: Arg = Arg {
    name: "text",
    about: "What the card says, or what each of several cards says — they land in the order they are given. A card's first line is its title, written as plain text rather than a heading.",
};
const TEXT_NOW: Arg = Arg {
    name: "text",
    about: "What the card should say now. Its first line is its title, written as plain text rather than a heading.",
};
const NAME: Arg = Arg {
    name: "name",
    about: "What the column is called, or what each of several is called — they are added in the order they are given.",
};
const NAME_NOW: Arg = Arg {
    name: "name",
    about: "What the column should be called now.",
};

const DESCRIPTION: Arg = Arg {
    name: "description",
    about: "What the board's description should say now, markdown: the guide for working its cards. Empty to take it off.",
};

const BOARD_NAME: Arg = Arg {
    name: "name",
    about: "What the new board is called.",
};
const BOARD_NAME_NOW: Arg = Arg {
    name: "name",
    about: "What the board should be called now.",
};
const KEY: Arg = Arg {
    name: "key",
    about: "A unique board key for card handles, such as ROAD. Normalized to uppercase letters and digits.",
};
/// The key where changing it is the optional half of a rename. Its own const
/// because the consequence is the whole of what a caller needs told, and
/// [`KEY`] is read by a caller who has no handles yet.
const KEY_NOW: Arg = Arg {
    name: "key",
    about: "A new key for card handles, such as ROAD. Every handle on the board is read off it, so ROAD-12 becomes BACK-12. Left out, the key does not change.",
};

pub static TOOLS: [Tool; 20] = [
    Tool {
        name: "board_add",
        description: "Create a board with a name and unique key. Returns its id, project number, key, and columns. Use board_add_column to add columns.",
        schema: |bound| fields(bound, &[PROJECT, BOARD_NAME, KEY]),
        writes: true,
        deletes: false,
        call: add,
    },
    Tool {
        name: "board_list",
        description: "List the project's boards, with how much is on each. Archived boards are left out unless archived says include or only.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT]);
            super::offer_archived(&mut schema);
            schema
        },
        writes: false,
        deletes: false,
        call: list,
    },
    Tool {
        name: "board_search",
        description: "Find which open project a board is in, by its key (ROAD), a card handle on it (ROAD-12) or its name. Answers every board that matches, with its project's path to pass to the other board tools. Archived boards are left out unless archived says include or only.",
        schema: |_| {
            let mut schema = fields(false, &[SOUGHT]);
            many(&mut schema, SOUGHT);
            super::offer_archived(&mut schema);
            schema
        },
        writes: false,
        deletes: false,
        call: search,
    },
    Tool {
        name: "board_search_cards",
        description: "Find text in the cards of the project's boards. Answers each matching card with its handle, its board, its column and the line it matched. Cards on archived boards are left out unless archived says include or only.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, QUERY]);
            super::offer_archived(&mut schema);
            schema
        },
        writes: false,
        deletes: false,
        call: search_cards,
    },
    Tool {
        name: "board_rename",
        description: "Rename a board, and optionally re-key it. A key another board here already has is refused.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARD, BOARD_NAME_NOW]);
            schema["properties"][KEY_NOW.name] = json!({
                "type": "string",
                "description": KEY_NOW.about,
            });
            schema
        },
        writes: true,
        deletes: false,
        call: rename,
    },
    Tool {
        name: "board_read",
        description: "Read one board: its description, which is the guide for working its cards, then its columns and the cards under them by handle and first line, 50 to a column. A column holding more says so; read the rest with column and after. Read a card's whole text with board_read_card.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARD]);
            super::optional(&mut schema, ONE_COLUMN, "string");
            super::optional(&mut schema, AFTER, "string");
            schema
        },
        writes: false,
        deletes: false,
        call: read,
    },
    Tool {
        name: "board_read_card",
        description: "Read one card or several by handle: each one's whole text, its column, whether it is busy, the cards it waits on, the cards waiting on it and the session that last held it, after the description of the board it is on.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, CARDS]);
            many(&mut schema, CARDS);
            schema
        },
        writes: false,
        deletes: false,
        call: read_card,
    },
    Tool {
        name: "board_describe",
        description: "Replace a board's description: the guide every agent working its cards reads, answered by board_read and board_read_card.",
        schema: |bound| fields(bound, &[PROJECT, BOARD, DESCRIPTION]),
        writes: true,
        deletes: false,
        call: describe,
    },
    Tool {
        name: "board_archive",
        description: "Put a board away, or bring one back. An archived board is listed under the divider rather than gone, and its cards keep their handles.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARDS]);
            many(&mut schema, BOARDS);
            super::defaulted(&mut schema, ARCHIVED, "boolean", json!(true));
            schema
        },
        writes: true,
        deletes: false,
        call: archive,
    },
    Tool {
        name: "board_remove",
        description: "Delete a board and every card on it. This cannot be undone; archive it instead to put it away.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARDS]);
            many(&mut schema, BOARDS);
            schema
        },
        writes: true,
        deletes: true,
        call: remove,
    },
    Tool {
        name: "board_add_card",
        description: "Put a new card at the end of a column, or several in one write, and answer their handles.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARD, COLUMN, TEXT]);
            many(&mut schema, TEXT);
            schema
        },
        writes: true,
        deletes: false,
        call: add_card,
    },
    Tool {
        name: "board_rewrite_card",
        description: "Replace what a card says.",
        schema: |bound| fields(bound, &[PROJECT, CARD, TEXT_NOW]),
        writes: true,
        deletes: false,
        call: rewrite_card,
    },
    Tool {
        name: "board_set_card_busy",
        description: "Tag one card or several busy while working on them, and take the tag off when the turn is over. Busy also links the calling session when available. Whether a card is done is its column: use board_move_card for that.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, CARDS, BUSY]);
            schema["properties"][BUSY.name]["type"] = json!("boolean");
            many(&mut schema, CARDS);
            schema
        },
        writes: true,
        deletes: false,
        call: set_card_busy,
    },
    Tool {
        name: "board_set_card_blockers",
        description: "Say which cards a card waits on.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, CARD, BLOCKERS]);
            many(&mut schema, BLOCKERS);
            schema
        },
        writes: true,
        deletes: false,
        call: set_card_blockers,
    },
    Tool {
        name: "board_move_card",
        description: "Carry a card or several to the end of another column, another board, or a board in another project. Moving to another board gives each a new handle. Answers the cards waiting on each one moved.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, CARDS]);
            for arg in [COLUMN, TO_BOARD, TO_PROJECT] {
                super::optional(&mut schema, arg, "string");
            }
            many(&mut schema, CARDS);
            schema
        },
        writes: true,
        deletes: false,
        call: move_card,
    },
    Tool {
        name: "board_remove_card",
        description: "Take a card off its board for good, or several in one write. They may be on different boards.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, CARDS]);
            many(&mut schema, CARDS);
            schema
        },
        writes: true,
        deletes: true,
        call: remove_card,
    },
    Tool {
        name: "board_add_column",
        description: "Add a column at the right-hand end of a board, or several in one write.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARD, NAME]);
            many(&mut schema, NAME);
            schema
        },
        writes: true,
        deletes: false,
        call: add_column,
    },
    Tool {
        name: "board_rename_column",
        description: "Rename a column. Cards keep the handles they already have.",
        schema: |bound| fields(bound, &[PROJECT, BOARD, COLUMN, NAME_NOW]),
        writes: true,
        deletes: false,
        call: rename_column,
    },
    Tool {
        name: "board_move_column",
        description: "Put a column in front of another, or at the right-hand end.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARD, COLUMN]);
            schema["properties"][BEFORE_COLUMN.name] = json!({
                "type": "string",
                "description": BEFORE_COLUMN.about,
            });
            schema
        },
        writes: true,
        deletes: false,
        call: move_column,
    },
    Tool {
        name: "board_remove_column",
        description: "Drop an empty column, or several in one write. A column holding cards is refused — empty it first.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, BOARD, COLUMNS]);
            many(&mut schema, COLUMNS);
            schema
        },
        writes: true,
        deletes: false,
        call: remove_column,
    },
];

// ── the tools ────────────────────────────────────────────────────

fn add(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let name = args.text(BOARD_NAME)?.trim().to_owned();
    if name.is_empty() {
        return Err(Trouble::Refused("A board needs a name.".into()));
    }
    let key = args.text(KEY)?.to_owned();
    let view = rail::board_view();
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board: Board = desk
            .call(|boards| boards.create(here.clone(), name, key, view))
            .map_err(Trouble::Refused)?
            .into();
        let lanes = Lane::first(&board);
        Ok(Answer::said(outline(&desk, &board, &lanes, &here))
            .with(shape(&desk, &board, &lanes, &here)))
    })?
}

/// The name, and the key with it where one was given, in one call.
fn rename(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(BOARD)?;
    let name = args.text(BOARD_NAME_NOW)?.trim().to_owned();
    if name.is_empty() {
        return Err(Trouble::Refused("A board needs a name.".into()));
    }
    let key = args.maybe(KEY_NOW).map(str::to_owned);
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let was = match board.name.is_empty() {
            true => board.id.clone(),
            false => board.name.clone(),
        };
        desk.call(|boards| boards.rename(here.clone(), board.id.clone(), name.clone(), key))
            .map_err(Trouble::Refused)?;
        let now = self::board(&desk, &here, &board.id)?;
        let said = match now.key != board.key {
            true => format!(
                "{was} is now {name}, and {}-1 is now {}-1",
                board.key, now.key
            ),
            false => format!("{was} is now {name}"),
        };
        let lanes = Lane::first(&now);
        Ok(Answer::said(said).with(shape(&desk, &now, &lanes, &here)))
    })?
}

fn describe(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(BOARD)?;
    let description = args.text(DESCRIPTION)?.trim().to_owned();
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let empty = description.is_empty();
        desk.call(|boards| boards.describe(here.clone(), board.id.clone(), description));
        Ok(Answer::said(match empty {
            true => format!("{} has no description", spoken(&board)),
            false => format!("{} is described", spoken(&board)),
        }))
    })?
}

/// One board or a run of them, put away or brought back. Every one is found
/// before any is written.
fn archive(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let archived = args.boolean(ARCHIVED, true)?;
    let needles = args.list(BOARDS)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let found = needles
            .iter()
            .map(|needle| board(&desk, &here, needle))
            .collect::<Result<Vec<_>, _>>()?;
        for board in &found {
            desk.call(|boards| boards.archive(here.clone(), board.id.clone(), archived));
        }
        let said: Vec<String> = found.iter().map(spoken).collect();
        let what = match archived {
            true => "put away",
            false => "brought back",
        };
        Ok(Answer::said(format!("{} {what}", said.join(", "))))
    })?
}

/// One board or a run of them, off the disk for good. Every one is found
/// before any is removed.
fn remove(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needles = args.list(BOARDS)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let found = needles
            .iter()
            .map(|needle| board(&desk, &here, needle))
            .collect::<Result<Vec<_>, _>>()?;
        for board in &found {
            desk.call(|boards| boards.remove(here.clone(), board.id.clone()));
        }
        let gone: Vec<String> = found.iter().map(spoken).collect();
        Ok(Answer::said(format!("{} deleted", gone.join(", "))))
    })?
}

/// What to call a board out loud: its key and name, which is how the listing
/// says it.
fn spoken(board: &Board) -> String {
    match board.name.is_empty() {
        true => board.key.clone(),
        false => format!("{} ({})", board.key, board.name),
    }
}

fn list(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let filter = super::archived(&args)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let boards: Vec<Board> = desk
            .list(&here)?
            .into_iter()
            .filter(|board| filter.keeps(board.archived))
            .collect();
        if boards.is_empty() {
            return Ok(Answer::said(match filter {
                Archived::Exclude => "this project has no boards that are not archived",
                Archived::Include => "this project has no boards",
                Archived::Only => "this project has no archived boards",
            }));
        }
        let data = boards
            .iter()
            .map(|board| {
                json!({
                    "id": board.id,
                    "number": board.number,
                    "key": board.key,
                    "name": board.name,
                    "archived": board.archived,
                    "columns": board.columns.len(),
                    "cards": count(board),
                })
            })
            .collect::<Vec<_>>();
        Ok(Answer::said(listing(&boards)).with(json!({ "boards": data })))
    })?
}

fn search(args: Args<'_>) -> Outcome {
    let open = rail::open();
    if open.is_empty() {
        return Err(Trouble::Refused("cydonia has no project open".into()));
    }
    let filter = super::archived(&args)?;
    let needles = args.list(SOUGHT)?;
    let boards: Vec<(PathBuf, Board)> = rail::boards(|boards| {
        let desk = Desk::new(boards);
        open.iter()
            .flat_map(|path| {
                desk.list(path)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|board| filter.keeps(board.archived))
                    .map(move |board| (path.clone(), board))
            })
            .collect()
    })?;
    let mut said = Vec::new();
    let mut data = Vec::new();
    for needle in needles {
        let needle = needle.trim();
        let key = match reference::parse(needle) {
            Some(Reference {
                target: Target::Card { key, .. },
                ..
            }) => key,
            _ => needle,
        };
        let found: Vec<&(PathBuf, Board)> = boards
            .iter()
            .filter(|(_, board)| same(&board.key, key) || same(&board.name, needle))
            .collect();
        if found.is_empty() {
            said.push(format!("no board {needle} in any open project"));
        }
        for (path, board) in found {
            said.push(format!(
                "{needle}: {} ({}) in {}{}",
                board.label(),
                board.key,
                path.display(),
                archived_mark(board.archived)
            ));
            data.push(json!({
                "sought": needle,
                "project": path,
                "id": board.id,
                "number": board.number,
                "key": board.key,
                "name": board.name,
                "archived": board.archived,
            }));
        }
    }
    Ok(Answer::said(said.join("\n")).with(json!({ "boards": data })))
}

/// The cards whose text holds the query, one hit per card at its first
/// matching line, in board and column order.
fn search_cards(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let filter = super::archived(&args)?;
    let query = Query::literal(args.text(QUERY)?)
        .ok_or_else(|| Trouble::Refused("query is empty".to_owned()))?;
    let boards: Vec<Board> = rail::boards(|boards| Desk::new(boards).list(&here))??
        .into_iter()
        .filter(|board| filter.keeps(board.archived))
        .collect();
    let (tx, rx) = mpsc::channel();
    let sources: Vec<&(dyn Searchable + Sync)> = boards
        .iter()
        .map(|board| board as &(dyn Searchable + Sync))
        .collect();
    search::run(&sources, &query, &tx);
    drop(tx);
    let mut lines: HashMap<String, String> = HashMap::new();
    for hit in rx {
        if let Block::Card(id) = hit.block {
            lines.entry(id).or_insert(hit.line);
        }
    }
    let mut said: Vec<String> = Vec::new();
    let mut hits: Vec<Value> = Vec::new();
    let mut more = false;
    'boards: for board in &boards {
        for column in &board.columns {
            for card in &column.cards {
                let Some(line) = lines.get(&card.id) else {
                    continue;
                };
                if hits.len() == HITS {
                    more = true;
                    break 'boards;
                }
                let handle = board.handle_of(card).unwrap_or_else(|| card.id.clone());
                let snippet = super::session::snippet(line);
                said.push(format!(
                    "{handle} · {} · {}{} — {snippet}",
                    spoken(board),
                    column.name,
                    archived_mark(board.archived)
                ));
                hits.push(json!({
                    "id": card.id,
                    "handle": handle,
                    "board": {
                        "id": board.id,
                        "key": board.key,
                        "name": board.name,
                        "archived": board.archived,
                    },
                    "column": { "id": column.id, "name": column.name },
                    "text": snippet,
                }));
            }
        }
    }
    if hits.is_empty() {
        return Ok(
            Answer::said(format!("no card matches {}", query.text())).with(json!({ "hits": [] }))
        );
    }
    let mut text = said.join("\n");
    if more {
        text.push_str(&format!(
            "\n… more than {HITS} cards match; narrow the query"
        ));
    }
    Ok(Answer::said(text).with(json!({ "hits": hits, "more": more })))
}

/// What follows a board or card from an archived board in an answer.
fn archived_mark(archived: bool) -> &'static str {
    match archived {
        true => " — archived",
        false => "",
    }
}

fn read(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(BOARD)?;
    let (after, one) = (args.maybe(AFTER), args.maybe(ONE_COLUMN));
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let after = match after {
            Some(needle) => Some(card_on(&board, needle)?),
            None => None,
        };
        let column = match (one, &after) {
            (Some(needle), _) => Some(column(&board, needle)?),
            (None, Some(card)) => board.column_of(card).map(|column| column.id.clone()),
            (None, None) => None,
        };
        let lanes = match &column {
            Some(id) => vec![Lane::of(&board, id, after.as_deref())?],
            None => Lane::first(&board),
        };
        Ok(Answer::said(outline(&desk, &board, &lanes, &here))
            .with(shape(&desk, &board, &lanes, &here)))
    })?
}

/// Board `id` of the project at `here` as `board_read` answers it with no
/// column named.
pub(crate) fn listed(here: &Path, id: &str) -> Outcome {
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, here, id)?;
        let lanes = Lane::first(&board);
        Ok(Answer::said(outline(&desk, &board, &lanes, here))
            .with(shape(&desk, &board, &lanes, here)))
    })?
}

fn read_card(args: Args<'_>) -> Outcome {
    let here = root(&args)?;
    cards(here, &args.list(CARDS)?)
}

/// The cards `needles` name in the project at `here`, whole.
pub(crate) fn cards(here: &Path, needles: &[&str]) -> Outcome {
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let mut said: Vec<String> = Vec::new();
        let mut data: Vec<Value> = Vec::new();
        let mut described: Vec<String> = Vec::new();
        for needle in needles {
            let (board, id) = locate(&desk, here, needle)?;
            if !board.description.is_empty() && !described.contains(&board.id) {
                said.push(format!(
                    "{} — description\n\n{}",
                    spoken(&board),
                    board.description
                ));
                described.push(board.id.clone());
            }
            let card = board.card(&id).expect("located on this board");
            let column = board.column_of(&id).expect("located in a column");
            let handle = named(&board, &id);
            let mut head = format!("{handle} · {}", column.name);
            if card.busy {
                head.push_str(" · busy");
            }
            let blockers = named_cards(&desk, here, &card.blocked_by);
            if !blockers.is_empty() {
                head.push_str(&format!(" · blocked by {}", blockers.join(", ")));
            }
            let waiting = named_cards(&desk, here, &card.blocks);
            if !waiting.is_empty() {
                head.push_str(&format!(" · blocks {}", waiting.join(", ")));
            }
            said.push(format!("{head}\n\n{}", card.text));
            data.push(json!({
                "id": card.id,
                "handle": board.handle_of(card),
                "board": {
                    "id": board.id,
                    "key": board.key,
                    "name": board.name,
                    "description": board.description,
                },
                "column": { "id": column.id, "name": column.name },
                "text": card.text,
                "busy": card.busy,
                "blocked_by": blockers,
                "blocks": waiting,
                "session": card.session,
            }));
        }
        Ok(Answer::said(said.join("\n\n")).with(json!({ "cards": data })))
    })?
}

/// One card or a run of them, into one lane, in the order they were given.
fn add_card(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(BOARD)?;
    let lane = args.text(COLUMN)?;
    let texts = args.list(TEXT)?;
    let session = args.session().map(str::to_owned);
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let column = column(&board, lane)?;
        let name = board
            .column(&column)
            .map(|column| column.name.clone())
            .unwrap_or_default();
        let ids: Vec<String> = texts
            .iter()
            .filter_map(|text| {
                desk.call(|boards| {
                    boards.add_card(
                        here.clone(),
                        board.id.clone(),
                        column.clone(),
                        (*text).to_owned(),
                        false,
                        session.clone(),
                    )
                })
            })
            .collect();
        let board = self::board(&desk, &here, &board.id)?;
        let mut added: Vec<Value> = Vec::new();
        let mut handles: Vec<String> = Vec::new();
        for id in ids {
            let handle = named(&board, &id);
            added.push(json!({ "id": id, "handle": handle }));
            handles.push(handle);
        }
        Ok(
            Answer::said(format!("{} added to {name}", handles.join(", ")))
                .with(json!({ "cards": added })),
        )
    })?
}

fn rewrite_card(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(CARD)?;
    let text = args.text(TEXT_NOW)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let (board, id) = locate(&desk, &here, needle)?;
        let handle = named(&board, &id);
        desk.call(|boards| {
            boards.rewrite_card(here.clone(), board.id.clone(), id, text.to_owned())
        });
        Ok(Answer::said(format!("{handle} now reads: {}", line(text))))
    })?
}

/// One card or a run of them, which may sit on different boards. Every card
/// is located before any is tagged: a refusal on any of them is the whole
/// call refused.
fn set_card_busy(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let busy = match args.value(BUSY) {
        Some(Value::Bool(busy)) => *busy,
        _ => {
            return Err(Trouble::Invalid(format!(
                "{} is required, as a boolean",
                BUSY.name
            )));
        }
    };
    let needles = args.list(CARDS)?;
    let session = args.session().map(str::to_owned);
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let found: Vec<(Board, String)> = needles
            .iter()
            .map(|needle| locate(&desk, &here, needle))
            .collect::<Result<_, _>>()?;
        let mut tagged: Vec<Value> = Vec::new();
        let mut handles: Vec<String> = Vec::new();
        for (board, id) in found {
            let handle = named(&board, &id);
            desk.call(|boards| {
                boards.set_busy(
                    here.clone(),
                    board.id.clone(),
                    id.clone(),
                    busy,
                    session.clone(),
                )
            });
            tagged.push(json!({ "id": id, "handle": handle, "busy": busy }));
            handles.push(handle);
        }
        let named = handles.join(", ");
        let are = match handles.len() {
            1 => "is",
            _ => "are",
        };
        Ok(Answer::said(match busy {
            true => format!("{named} {are} busy"),
            false => format!("{named} {are} no longer busy"),
        })
        .with(json!({ "cards": tagged })))
    })?
}

/// Every blocker is located before anything is written, so a name that misses
/// refuses the whole call. Each is kept as the card's project writes it.
fn set_card_blockers(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(CARD)?;
    let needles = args.any_list(BLOCKERS)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let (board, id) = locate(&desk, &here, needle)?;
        let handle = named(&board, &id);
        let mut written: Vec<String> = Vec::new();
        for needle in needles {
            let (path, on, blocker) = blocker_in(&desk, &here, needle)?;
            if path == here && blocker == id {
                return Err(Trouble::Refused(format!("{handle} cannot wait on itself")));
            }
            let card = on.card(&blocker).expect("located on this board");
            let (Some(number), false) = (card.handle, on.key.is_empty()) else {
                return Err(Trouble::Refused(format!(
                    "{} has no handle to be named by",
                    named(&on, &blocker)
                )));
            };
            let name = reference::project_name(&path).unwrap_or_default();
            written.push(
                Reference {
                    project: Some(&name),
                    target: Target::Card {
                        key: &on.key,
                        handle: number,
                    },
                }
                .relative(path == here)
                .to_string(),
            );
        }
        let card = board.card(&id).expect("located on this board");
        Place::of(&here, &board, card)
            .ok_or_else(|| Trouble::Refused(format!("{handle} has no handle to be named by")))?;
        let written = desk
            .call(|boards| boards.set_blockers(here.clone(), board.id.clone(), id.clone(), written))
            .map_err(|missing| Trouble::Refused(format!("{missing} names no card")))?;
        Ok(Answer::said(match written.is_empty() {
            true => format!("{handle} waits on nothing"),
            false => format!("{handle} waits on {}", written.join(", ")),
        })
        .with(json!({ "id": id, "handle": handle, "blocked_by": written })))
    })?
}

/// One card or a run of them, which may sit on different boards, moved to one
/// landing.
///
/// Every card is located and every lane resolved before any of them moves: a
/// refusal is the whole call refused.
fn move_card(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needles = args.list(CARDS)?;
    let landing = match args.maybe(TO_PROJECT) {
        Some(named) => on_the_rail(Path::new(named))?.to_path_buf(),
        None => here.clone(),
    };
    let (to_board, lane_named) = (args.maybe(TO_BOARD), args.maybe(COLUMN));
    let lane_needed = args.text(COLUMN);
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let found: Vec<(Board, String)> = needles
            .iter()
            .map(|needle| locate(&desk, &here, needle))
            .collect::<Result<_, _>>()?;
        let spoken = found
            .iter()
            .map(|(board, id)| named(board, id))
            .collect::<Vec<_>>()
            .join(", ");
        // Read before the move: a card carried to another board takes a new
        // handle, and the cards naming it are named under it.
        let before: Vec<(String, String, Place, Vec<Counterpart>)> = found
            .iter()
            .filter_map(|(board, id)| {
                let (place, others) = ends(&desk, &here, board, board.card(id)?)?;
                Some((id.clone(), named(board, id), place, others))
            })
            .collect();
        let blocks: Vec<(String, Vec<String>)> = before
            .iter()
            .map(|(_, said, place, others)| (said.clone(), waiting(place, others)))
            .filter(|(_, waiting)| !waiting.is_empty())
            .collect();
        // Another board is named, or another project is — a project on its
        // own is not a destination.
        let elsewhere = match (to_board, landing == here) {
            (None, true) => None,
            (None, false) => {
                return Err(Trouble::Refused(format!(
                    "name the board in {} to move {spoken} to — it has {}",
                    landing.display(),
                    keys(&desk.list(&landing)?)
                )));
            }
            (Some(needle), _) => Some(needle),
        };
        let sources = by_board(found);
        let Some(needle) = elsewhere else {
            return within(&desk, &here, sources, lane_needed?, &spoken)
                .map(|answer| blocking(answer, &blocks));
        };
        let to = self::board(&desk, &landing, needle)?;
        // The board they are already on, where it is the one being moved to:
        // those cards change lanes rather than being carried.
        let home = (landing == here).then(|| to.id.clone());
        if sources
            .iter()
            .all(|(board, _)| home.as_deref() == Some(&board.id))
        {
            return within(&desk, &here, sources, lane_needed?, &spoken)
                .map(|answer| blocking(answer, &blocks));
        }
        if to.columns.is_empty() {
            return Err(Trouble::Refused(format!(
                "{spoken} has nowhere to land on {} — it has no columns",
                to.label()
            )));
        }
        let lane = match lane_named {
            Some(named) => Some(column(&to, named)?),
            None => None,
        };
        let mut carried: Vec<String> = Vec::new();
        let mut landings: Vec<(String, artifact::board::Landed)> = Vec::new();
        for (board, ids) in sources {
            if home.as_deref() == Some(&board.id) {
                // Cards already on the destination, named alongside cards
                // that are not: moved to the lane asked for, else left.
                if let Some(lane) = &lane {
                    for id in &ids {
                        desk.call(|boards| {
                            boards.move_card(
                                here.clone(),
                                to.id.clone(),
                                id.clone(),
                                lane.clone(),
                                None,
                            )
                        });
                        carried.push(named(&to, id));
                    }
                }
                continue;
            }
            for id in &ids {
                let landed = desk
                    .call(|boards| {
                        boards.carry_card(
                            here.clone(),
                            board.id.clone(),
                            id.clone(),
                            landing.clone(),
                            to.id.clone(),
                            lane.clone(),
                        )
                    })
                    .map_err(Trouble::Refused)?;
                carried.push(landed.said.clone());
                landings.push((id.clone(), landed));
            }
        }
        let to = self::board(&desk, &landing, &to.id)?;
        let mut blocks: Vec<(String, Vec<String>)> = Vec::new();
        for (id, landed) in &landings {
            let Some((_, _, _, others)) = before.iter().find(|(held, ..)| held == id) else {
                continue;
            };
            let Some(handle) = to.card(&landed.id).and_then(|card| card.handle) else {
                continue;
            };
            let at = Place {
                project: landing.clone(),
                key: to.key.clone(),
                handle,
            };
            let named = waiting(&at, others);
            if !named.is_empty() {
                blocks.push((landed.said.clone(), named));
            }
        }
        Ok(blocking(
            Answer::said(format!(
                "{spoken} moved to {} as {}",
                to.label(),
                carried.join(", ")
            ))
            .with(json!({
                "cards": carried,
                "board": to.id,
                "project": landing,
            })),
            &blocks,
        ))
    })?
}

/// The cards waiting on the card at `place`, of `others` found at its
/// references, as its project writes them.
fn waiting(place: &Place, others: &[Counterpart]) -> Vec<String> {
    others
        .iter()
        .filter(|other| !other.awaited)
        .map(|other| other.place.written(&place.project))
        .collect()
}

/// A move's answer, with what waits on each card moved: `handle` and the
/// cards naming it in their blockers.
fn blocking(mut answer: Answer, blocks: &[(String, Vec<String>)]) -> Answer {
    if blocks.is_empty() {
        return answer;
    }
    for (handle, waiting) in blocks {
        answer
            .text
            .push_str(&format!("\n{handle} blocks {}", waiting.join(", ")));
    }
    let blocks: serde_json::Map<String, Value> = blocks
        .iter()
        .map(|(handle, waiting)| (handle.clone(), json!(waiting)))
        .collect();
    let mut data = answer.data.take().unwrap_or_else(|| json!({}));
    if let Some(object) = data.as_object_mut() {
        object.insert("blocks".to_owned(), Value::Object(blocks));
    }
    answer.with(data)
}

/// The same move, between the lanes of the boards the cards are already on —
/// a lane of each board, since a run of cards may span several. Every lane is
/// found before any card moves.
fn within(
    desk: &Desk<'_>,
    here: &Path,
    sources: Vec<(Board, Vec<String>)>,
    lane: &str,
    spoken: &str,
) -> Outcome {
    let mut ready: Vec<(Board, Vec<String>, String)> = Vec::new();
    for (board, ids) in sources {
        let to = column(&board, lane)?;
        ready.push((board, ids, to));
    }
    let mut name = String::new();
    for (board, ids, to) in ready {
        if let Some(column) = board.column(&to) {
            name = column.name.clone();
        }
        for id in ids {
            desk.call(|boards| {
                boards.move_card(here.to_path_buf(), board.id.clone(), id, to.clone(), None)
            });
        }
    }
    Ok(Answer::said(format!("{spoken} moved to {name}")))
}

/// One card or a run of them, which may sit on different boards. Every card
/// is located before any is removed.
fn remove_card(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needles = args.list(CARDS)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let found: Vec<(Board, String)> = needles
            .iter()
            .map(|needle| locate(&desk, &here, needle))
            .collect::<Result<_, _>>()?;
        let mut gone: Vec<String> = Vec::new();
        for (board, id) in found {
            let handle = named(&board, &id);
            let text = board
                .card(&id)
                .map(|card| card.text.clone())
                .unwrap_or_default();
            desk.call(|boards| boards.remove_card(here.clone(), board.id.clone(), id));
            gone.push(format!("{handle} — {}", line(&text)));
        }
        Ok(Answer::said(format!("removed {}", gone.join("; "))))
    })?
}

/// One column or a run of them, at the right-hand end in the order given.
fn add_column(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(BOARD)?;
    let names = args.list(NAME)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let ids: Vec<String> = names
            .iter()
            .filter_map(|name| {
                desk.call(|boards| {
                    boards.add_column(
                        here.clone(),
                        board.id.clone(),
                        (*name).to_owned(),
                        None,
                        false,
                    )
                })
            })
            .collect();
        let board = self::board(&desk, &here, &board.id)?;
        let mut added: Vec<Value> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for column in ids.iter().filter_map(|id| board.column(id)) {
            added.push(json!({ "id": column.id, "name": column.name }));
            names.push(column.name.clone());
        }
        Ok(
            Answer::said(format!("{} added to {}", names.join(", "), board.label()))
                .with(json!({ "columns": added })),
        )
    })?
}

fn rename_column(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let (needle, lane, name) = (args.text(BOARD)?, args.text(COLUMN)?, args.text(NAME_NOW)?);
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let id = column(&board, lane)?;
        let was = board
            .column(&id)
            .map(|column| column.name.clone())
            .unwrap_or_default();
        desk.call(|boards| {
            boards.rename_column(here.clone(), board.id.clone(), id, name.to_owned())
        });
        Ok(Answer::said(format!("{was} is now {name}")))
    })?
}

fn move_column(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let (needle, lane, before) = (
        args.text(BOARD)?,
        args.text(COLUMN)?,
        args.maybe(BEFORE_COLUMN),
    );
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let id = column(&board, lane)?;
        let before = match before {
            Some(named) => Some(column(&board, named)?),
            None => None,
        };
        let name = board
            .column(&id)
            .map(|column| column.name.clone())
            .unwrap_or_default();
        let anchor = before
            .as_deref()
            .and_then(|before| board.column(before))
            .map(|column| column.name.clone());
        if !desk.call(|boards| boards.move_column(here.clone(), board.id.clone(), id, before)) {
            return Err(Trouble::Refused(format!(
                "{name} is already where it is being sent"
            )));
        }
        Ok(Answer::said(match anchor {
            Some(anchor) => format!("{name} now sits in front of {anchor}"),
            None => format!("{name} now sits at the end"),
        }))
    })?
}

/// One column or a run of them. Every lane is found and checked empty before
/// any is dropped.
fn remove_column(args: Args<'_>) -> Outcome {
    let here = root(&args)?.to_path_buf();
    let needle = args.text(BOARD)?;
    let needles = args.list(COLUMNS)?;
    rail::boards(|boards| {
        let desk = Desk::new(boards);
        let board = board(&desk, &here, needle)?;
        let mut lanes: Vec<(String, String)> = Vec::new();
        for needle in &needles {
            let id = column(&board, needle)?;
            let Some(column) = board.column(&id) else {
                continue;
            };
            if !column.cards.is_empty() {
                return Err(Trouble::Refused(format!(
                    "{} still holds cards — a column is only where work sits, so move them out first",
                    column.name
                )));
            }
            lanes.push((id, column.name.clone()));
        }
        let mut names: Vec<String> = Vec::new();
        for (id, name) in lanes {
            desk.call(|boards| boards.remove_column(here.clone(), board.id.clone(), id));
            names.push(name);
        }
        Ok(Answer::said(format!(
            "{} removed from {}",
            names.join(", "),
            board.label()
        )))
    })?
}

// ── addressing ───────────────────────────────────────────────────

/// The runtime's boards, as one tool call works them, and the boards of each
/// project it read to find the other end of a card's references.
struct Desk<'a> {
    boards: RefCell<&'a mut dyn Handler>,
    read: RefCell<Vec<(PathBuf, Vec<Board>)>>,
}

impl<'a> Desk<'a> {
    fn new(boards: &'a mut dyn Handler) -> Self {
        Self {
            boards: RefCell::new(boards),
            read: RefCell::new(Vec::new()),
        }
    }

    /// The boards of the project at `project`, most recently written first.
    fn list(&self, project: &Path) -> Result<Vec<Board>, Trouble> {
        let held = self
            .boards
            .borrow_mut()
            .list(project.to_path_buf())
            .map_err(Trouble::Refused)?;
        Ok(held.into_iter().map(Board::from).collect())
    }

    /// Make a call on the boards. What was read before it is read again.
    fn call<T>(&self, call: impl FnOnce(&mut dyn Handler) -> T) -> T {
        self.read.borrow_mut().clear();
        call(*self.boards.borrow_mut())
    }
}

impl Shelf for Desk<'_> {
    fn project(&self, from: &Path, name: Option<&str>) -> Option<PathBuf> {
        match name {
            None => Some(from.to_path_buf()),
            Some(name) => super::project_named(name).ok(),
        }
    }

    fn card(&self, project: &Path, key: &str, handle: u64) -> Option<Found> {
        let at = self
            .read
            .borrow()
            .iter()
            .position(|(path, _)| path == project);
        let at = match at {
            Some(at) => at,
            None => {
                let boards = self.list(project).unwrap_or_default();
                let mut read = self.read.borrow_mut();
                read.push((project.to_path_buf(), boards));
                read.len() - 1
            }
        };
        let read = self.read.borrow();
        let board = read[at].1.iter().find(|board| board.keyed(key))?;
        Some(Found {
            board: board.id.clone(),
            key: board.key.clone(),
            card: board.card_at(handle)?.id.clone(),
        })
    }
}

/// The board a needle names: its number, id, key, or name, in that order.
fn board(desk: &Desk<'_>, here: &Path, needle: &str) -> Result<Board, Trouble> {
    let mut boards = desk.list(here)?;
    if let Some(number) = super::number_in(here, needle)? {
        return boards
            .iter()
            .position(|board| board.number == Some(number))
            .map(|at| boards.swap_remove(at))
            .ok_or_else(|| {
                Error::NotFound {
                    what: "board",
                    named: needle.to_owned(),
                }
                .into()
            });
    }
    let found = boards
        .iter()
        .position(|board| board.id == needle)
        .or_else(|| boards.iter().position(|board| same(&board.key, needle)))
        .or_else(|| boards.iter().position(|board| same(&board.name, needle)));
    match found {
        Some(at) => Ok(boards.swap_remove(at)),
        None => Err(Trouble::Refused(format!(
            "no board {needle} — this project has {}",
            keys(&boards)
        ))),
    }
}

/// The board a card is on, and the card's id on it. A handle names one card
/// across the whole project.
fn locate(desk: &Desk<'_>, here: &Path, needle: &str) -> Result<(Board, String), Trouble> {
    let mut boards = desk.list(here)?;
    if let Some(Reference {
        project: named,
        target: Target::Card { key, handle },
    }) = reference::parse(needle)
        && let Some(at) = boards.iter().position(|board| board.keyed(key))
    {
        if let Some(name) = named
            && !reference::names(here, name)
        {
            return Err(Trouble::Refused(format!(
                "{needle} is in project {name}, not this one — name that project"
            )));
        }
        let board = boards.swap_remove(at);
        let found = board.card_at(handle).map(|card| card.id.clone());
        return match found {
            Some(id) => Ok((board, id)),
            None => Err(Trouble::Refused(format!(
                "no {needle} on {}",
                board.label()
            ))),
        };
    }
    // Not a handle, so it is an id — and an id is not scoped to one board.
    for board in boards {
        if board.card(needle).is_some() {
            return Ok((board, needle.to_owned()));
        }
    }
    Err(Trouble::Refused(format!(
        "no card {needle} in this project"
    )))
}

/// The id of the card on `board` a needle names, by handle or id.
fn card_on(board: &Board, needle: &str) -> Result<String, Trouble> {
    let found = match reference::parse(needle) {
        Some(Reference {
            target: Target::Card { key, handle },
            ..
        }) if board.keyed(key) => board.card_at(handle),
        _ => board.card(needle),
    };
    found
        .map(|card| card.id.clone())
        .ok_or_else(|| Trouble::Refused(format!("no {needle} on {}", board.label())))
}

/// Located cards, one entry a board.
fn by_board(found: Vec<(Board, String)>) -> Vec<(Board, Vec<String>)> {
    let mut boards: Vec<(Board, Vec<String>)> = Vec::new();
    for (board, id) in found {
        match boards.iter_mut().find(|(held, _)| held.id == board.id) {
            Some((_, ids)) => ids.push(id),
            None => boards.push((board, vec![id])),
        }
    }
    boards
}

/// The id of the column a needle names. A name two columns share is refused.
fn column(board: &Board, needle: &str) -> Result<String, Trouble> {
    if let Some(found) = board.column(needle) {
        return Ok(found.id.clone());
    }
    let mut named = board
        .columns
        .iter()
        .filter(|column| same(&column.name, needle));
    let Some(first) = named.next() else {
        return Err(Trouble::Refused(format!(
            "no column {needle} on {} — it has {}",
            board.label(),
            columns(board)
        )));
    };
    match named.next() {
        None => Ok(first.id.clone()),
        Some(_) => Err(Trouble::Refused(format!(
            "{} has two columns called {needle} — name the one you mean by its id",
            board.label()
        ))),
    }
}

/// What to call a card out loud, falling back to its id on a board that has no
/// key to build a handle from.
fn named(board: &Board, id: &str) -> String {
    board
        .card(id)
        .and_then(|card| board.handle_of(card))
        .unwrap_or_else(|| id.to_owned())
}

/// Names match however they were capitalised. Ids never reach here.
fn same(held: &str, needle: &str) -> bool {
    held.eq_ignore_ascii_case(needle)
}

// ── rendering ────────────────────────────────────────────────────

/// One page of a column's cards: at most [`PAGE`] of them, from the start or
/// after one card.
struct Lane<'a> {
    column: &'a Column,
    after: Option<&'a Card>,
    cards: &'a [Card],
    /// How many of the column's cards come after this page.
    more: usize,
}

impl<'a> Lane<'a> {
    /// The first page of every column.
    fn first(board: &'a Board) -> Vec<Self> {
        board
            .columns
            .iter()
            .map(|column| Self::page(column, 0))
            .collect()
    }

    /// The page of `column` after the card `after`, or its first.
    fn of(board: &'a Board, column: &str, after: Option<&str>) -> Result<Self, Trouble> {
        let column = board.column(column).expect("resolved on this board");
        let Some(id) = after else {
            return Ok(Self::page(column, 0));
        };
        let at = column
            .cards
            .iter()
            .position(|card| card.id == id)
            .ok_or_else(|| {
                Trouble::Refused(format!("{} is not in {}", named(board, id), column.name))
            })?;
        Ok(Self::page(column, at + 1))
    }

    fn page(column: &'a Column, start: usize) -> Self {
        let end = (start + PAGE).min(column.cards.len());
        Self {
            column,
            after: start.checked_sub(1).map(|at| &column.cards[at]),
            cards: &column.cards[start..end],
            more: column.cards.len() - end,
        }
    }
}

/// One board, as a person would have written it down.
fn outline(desk: &Desk<'_>, board: &Board, lanes: &[Lane<'_>], here: &Path) -> String {
    let mut out = match board.key.is_empty() {
        true => board.label().to_owned(),
        false => format!("{} ({})", board.label(), board.key),
    };
    out = artifact::entry::label(board.number, &out);
    out.push_str(archived_mark(board.archived));
    if !board.description.is_empty() {
        out.push_str(&format!("\n\n{}", board.description));
    }
    if board.columns.is_empty() {
        out.push_str("\n\nno columns yet");
        return out;
    }
    let width = lanes
        .iter()
        .flat_map(|lane| lane.cards)
        .filter_map(|card| board.handle_of(card))
        .map(|handle| handle.chars().count())
        .max()
        .unwrap_or(0);
    for lane in lanes {
        out.push_str(&format!("\n\n{}", lane.column.name));
        if let Some(card) = lane.after {
            out.push_str(&format!(", after {}", named(board, &card.id)));
        }
        if lane.column.cards.is_empty() {
            out.push_str("\n  (empty)");
        }
        for card in lane.cards {
            let handle = board.handle_of(card).unwrap_or_else(|| card.id.clone());
            out.push_str(&format!("\n  {handle:<width$}  {}", line(&card.text)));
            if card.busy {
                out.push_str("  [busy]");
            }
            let blockers = named_cards(desk, here, &card.blocked_by);
            if !blockers.is_empty() {
                out.push_str(&format!("  (blocked by {})", blockers.join(", ")));
            }
        }
        if let Some(last) = lane.cards.last().filter(|_| lane.more > 0) {
            out.push_str(&format!(
                "\n  … {} more — read them with column {} and after {}",
                lane.more,
                lane.column.name,
                named(board, &last.id)
            ));
        }
    }
    out
}

/// Every board, one to a line.
fn listing(boards: &[Board]) -> String {
    boards
        .iter()
        .map(|board| {
            let held = match (board.columns.len(), count(board)) {
                (0, _) => "no columns".to_owned(),
                (columns, 0) => format!("{columns} columns, empty"),
                (columns, cards) => format!("{columns} columns, {cards} cards"),
            };
            format!(
                "{}  {held}{}",
                artifact::entry::label(board.number, &format!("{} ({})", board.label(), board.key)),
                archived_mark(board.archived)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The same board as fields, for a client that renders rather than reads.
fn shape(desk: &Desk<'_>, board: &Board, lanes: &[Lane<'_>], here: &Path) -> Value {
    json!({
        "id": board.id,
        "number": board.number,
        "key": board.key,
        "name": board.name,
        "archived": board.archived,
        "description": board.description,
        "columns": lanes
            .iter()
            .map(|lane| json!({
                "id": lane.column.id,
                "name": lane.column.name,
                "count": lane.column.cards.len(),
                "after": lane.after.map(|card| named(board, &card.id)),
                "cards": lane
                    .cards
                    .iter()
                    .map(|card| json!({
                        "id": card.id,
                        "handle": board.handle_of(card),
                        "title": line(&card.text),
                        "session": card.session,
                        "busy": card.busy,
                        "blocked_by": named_cards(desk, here, &card.blocked_by),
                    }))
                    .collect::<Vec<_>>(),
                "more": lane.more,
            }))
            .collect::<Vec<_>>(),
    })
}

/// Those of `list`, a card's references as the project at `here` writes
/// them, that still name a card.
fn named_cards(desk: &Desk<'_>, here: &Path, list: &[String]) -> Vec<String> {
    list.iter()
        .filter(|written| blocking::locate(desk, here, written).is_some())
        .cloned()
        .collect()
}

/// Where `card` of `board`, a board of the project at `here`, is, and the
/// cards its lists name. `None` for a card nothing can name.
fn ends(
    desk: &Desk<'_>,
    here: &Path,
    board: &Board,
    card: &Card,
) -> Option<(Place, Vec<Counterpart>)> {
    let place = Place::of(here, board, card)?;
    let others = blocking::counterparts(desk, here, card);
    Some((place, others))
}

/// The project, board and card `needle` names: a card reference as written in
/// the project at `here` — `DEV-12`, or `foo#DEV-12` in another open project —
/// or a card's id on a board of `here`.
fn blocker_in(
    desk: &Desk<'_>,
    here: &Path,
    needle: &str,
) -> Result<(PathBuf, Board, String), Trouble> {
    let path = match reference::parse(needle).and_then(|reference| reference.project) {
        Some(name) => super::project_named(name)?,
        None => here.to_path_buf(),
    };
    let (board, id) = locate(desk, &path, needle)?;
    Ok((path, board, id))
}

/// A card's first line.
fn line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

fn count(board: &Board) -> usize {
    board.columns.iter().map(|column| column.cards.len()).sum()
}

fn keys(boards: &[Board]) -> String {
    super::listing(
        boards
            .iter()
            .map(|board| format!("{} ({})", board.key, board.label())),
    )
}

fn columns(board: &Board) -> String {
    match board.columns.is_empty() {
        true => "no columns at all".to_owned(),
        false => board
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>()
            .join(", "),
    }
}
