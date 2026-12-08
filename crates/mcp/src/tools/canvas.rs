use crate::{
    rail,
    tool::{Answer, Arg, Args, Outcome, Tool, Trouble},
    tools::{self, PROJECT},
};
use artifact::{
    canvas::{Canvas, Edit},
    kind::Kind,
};
use serde_json::json;
use std::path::PathBuf;

pub(super) const CANVAS: Arg = Arg {
    name: "canvas",
    about: "The canvas's stable project reference, such as #12 or foo#12.",
};
const TITLE: Arg = Arg {
    name: "title",
    about: "What the new canvas is called.",
};
const VERSION: Arg = Arg {
    name: "version",
    about: "The exact version from canvas_read. A changed canvas refuses the edit.",
};
const EDIT: Arg = Arg {
    name: "edit",
    about: "Atomic edits: full nodes and edges to upsert, and remove_nodes/remove_edges id lists. Existing items keep their stacking position; new items append. Removing a node removes its incident edges.",
};

pub static TOOLS: [Tool; 3] = [
    Tool {
        name: "canvas_add",
        description: "Create an empty canvas entry and return its stable reference and version. Read the canvas format resource before editing it.",
        schema: |bound| tools::fields(bound, &[PROJECT, TITLE]),
        writes: true,
        deletes: false,
        call: add,
    },
    Tool {
        name: "canvas_read",
        description: "Read a canvas's complete JSON Canvas document and version by its stable entry reference.",
        schema: |bound| tools::fields(bound, &[PROJECT, CANVAS]),
        writes: false,
        deletes: false,
        call: read,
    },
    Tool {
        name: "canvas_edit",
        description: "Atomically upsert or remove canvas nodes and edges. Read first and pass its version. Invalid graphs or stale versions leave storage unchanged.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, CANVAS, VERSION, EDIT]);
            schema["properties"][EDIT.name] = json!({
                "type": "object", "description": EDIT.about, "additionalProperties": false,
                "properties": {
                    "nodes": {"type": "array", "items": {"type": "object"}},
                    "edges": {"type": "array", "items": {"type": "object"}},
                    "remove_nodes": {"type": "array", "items": {"type": "string"}},
                    "remove_edges": {"type": "array", "items": {"type": "string"}}
                }
            });
            schema
        },
        writes: true,
        deletes: false,
        call: edit,
    },
];

fn add(args: Args<'_>) -> Outcome {
    let root = tools::root(&args)?.to_path_buf();
    let title = args.text(TITLE)?.to_owned();
    let made = rail::canvases(|canvases| canvases.create(root, title, Default::default()))?
        .map_err(Trouble::Refused)?;
    Ok(answer(&made.into()))
}

pub(super) fn reference(args: &Args<'_>) -> Result<(PathBuf, u64, String), Trouble> {
    let (project, entry) = tools::entry_kind(args, CANVAS, Kind::Canvas)?;
    Ok((project, entry.number, entry.id))
}

fn read(args: Args<'_>) -> Outcome {
    let (project, _, id) = reference(&args)?;
    let canvas = rail::canvases(|canvases| canvases.read(project, id.clone()))?
        .ok_or_else(|| Trouble::Refused(format!("canvas {id} is no longer available")))?;
    Ok(answer(&canvas.into()))
}

fn edit(args: Args<'_>) -> Outcome {
    let edit: Edit = args.decode(EDIT)?;
    let (project, _, id) = reference(&args)?;
    let version = args.text(VERSION)?.to_owned();
    let edited = rail::canvases(|canvases| canvases.edit(project, id, edit, version))?
        .map_err(Trouble::Refused)?;
    Ok(answer(&edited.into()))
}

fn answer(canvas: &Canvas) -> Answer {
    let data = json!({
        "number": canvas.number, "id": canvas.id, "title": canvas.label(),
        "version": canvas.version, "document": canvas.document,
    });
    Answer::said(serde_json::to_string_pretty(&data).expect("canvas data serializes")).with(data)
}
