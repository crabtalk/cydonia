use crate::{
    rail,
    tool::{Answer, Arg, Args, Outcome, Tool, Trouble},
    tools::{self, PROJECT},
};
use artifact::{
    design::{Cell, Design},
    kind::Kind,
    project::fs,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) const DESIGN: Arg = Arg {
    name: "design",
    about: "The design's stable project reference, such as #12.",
};
pub(super) const ARTBOARD: Arg = Arg {
    name: "artboard",
    about: "Artboard id from design_read.",
};
const TITLE: Arg = Arg {
    name: "title",
    about: "The name to show.",
};
const ROW: Arg = Arg {
    name: "row",
    about: "The canvas row, from 0 at the top. One row per flow.",
};
const COLUMN: Arg = Arg {
    name: "column",
    about: "The column in its row, from 0 at the left. One column per step of the flow.",
};

pub static TOOLS: [Tool; 7] = [
    Tool {
        name: "design_add",
        description: "Create a Design entry for artboards to review.",
        schema: |bound| tools::fields(bound, &[PROJECT, TITLE]),
        writes: true,
        deletes: false,
        call: add,
    },
    Tool {
        name: "design_list",
        description: "List the project's designs and their stable references.",
        schema: |bound| tools::fields(bound, &[PROJECT]),
        writes: false,
        deletes: false,
        call: list,
    },
    Tool {
        name: "design_read",
        description: "Read a design's viewport, path and artboards.",
        schema: |bound| tools::fields(bound, &[PROJECT, DESIGN]),
        writes: false,
        deletes: false,
        call: read,
    },
    Tool {
        name: "design_add_artboard",
        description: "Add an artboard and return its project-relative index.html path. Write the artboard and its assets in that directory. Without a row and column it follows the last artboard in its row.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, DESIGN, TITLE]);
            tools::optional(&mut schema, ROW, "integer");
            tools::optional(&mut schema, COLUMN, "integer");
            schema
        },
        writes: true,
        deletes: false,
        call: add_artboard,
    },
    Tool {
        name: "design_move_artboard",
        description: "Move an artboard to a row and column of the canvas. One already there moves right, with the artboards after it in that row.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, DESIGN, ARTBOARD]);
            tools::required(&mut schema, ROW, "integer");
            tools::required(&mut schema, COLUMN, "integer");
            schema
        },
        writes: true,
        deletes: false,
        call: move_artboard,
    },
    Tool {
        name: "design_rename_artboard",
        description: "Change an artboard's title.",
        schema: |bound| tools::fields(bound, &[PROJECT, DESIGN, ARTBOARD, TITLE]),
        writes: true,
        deletes: false,
        call: rename_artboard,
    },
    Tool {
        name: "design_remove_artboard",
        description: "Remove an artboard from the design, and its directory with its files.",
        schema: |bound| tools::fields(bound, &[PROJECT, DESIGN, ARTBOARD]),
        writes: true,
        deletes: true,
        call: remove_artboard,
    },
];

fn add(args: Args<'_>) -> Outcome {
    let root = tools::root(&args)?;
    let (project, title) = (root.to_path_buf(), args.text(TITLE)?.to_owned());
    let design =
        rail::designs(|designs| designs.create(project, title))?.map_err(Trouble::Refused)?;
    Ok(answer(data(root, &design.into())?))
}

fn list(args: Args<'_>) -> Outcome {
    let root = tools::root(&args)?;
    let project = root.to_path_buf();
    let designs = rail::designs(|designs| designs.list(project))?
        .map_err(Trouble::Refused)?
        .into_iter()
        .map(|design| data(root, &design.into()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(answer(json!({ "designs": designs })))
}

fn read(args: Args<'_>) -> Outcome {
    let (root, design) = find(&args)?;
    Ok(answer(data(&root, &design)?))
}

fn add_artboard(args: Args<'_>) -> Outcome {
    let (root, design) = find(&args)?;
    let cell = match (count(&args, ROW)?, count(&args, COLUMN)?) {
        (None, None) => None,
        (Some(row), Some(column)) => Some(Cell { row, column }),
        _ => {
            return Err(Trouble::Invalid(
                "give both row and column, or neither".into(),
            ));
        }
    };
    let (project, id, title) = (
        root.clone(),
        design.id.clone(),
        args.text(TITLE)?.to_owned(),
    );
    let artboard = rail::designs(|designs| designs.add_artboard(project, id, title, cell))?
        .map_err(Trouble::Refused)?;
    let (root, design) = find(&args)?;
    let dir = relative_dir(&root, &design)?;
    let at = design
        .artboards
        .iter()
        .position(|held| held.id == artboard.id)
        .ok_or_else(|| Trouble::Refused(format!("artboard {} was removed", artboard.id)))?;
    let cell = design.cells()[at];
    Ok(answer(json!({
        "design": design.number, "id": artboard.id, "title": artboard.title,
        "path": dir.join(artboard.path()), "row": cell.row, "column": cell.column,
    })))
}

fn move_artboard(args: Args<'_>) -> Outcome {
    let (root, design) = find(&args)?;
    let id = args.text(ARTBOARD)?;
    if !design.artboards.iter().any(|artboard| artboard.id == id) {
        return Err(Trouble::Refused(format!("no artboard {id} in this design")));
    }
    let required = |arg| {
        count(&args, arg)?.ok_or_else(|| Trouble::Invalid(format!("{} is required", arg.name)))
    };
    let cell = Cell {
        row: required(ROW)?,
        column: required(COLUMN)?,
    };
    let (project, held, id) = (root.clone(), design.id.clone(), id.to_owned());
    rail::designs(|designs| designs.place(project, held, vec![(id, cell)]))?;
    let (root, design) = find(&args)?;
    Ok(answer(data(&root, &design)?))
}

fn rename_artboard(args: Args<'_>) -> Outcome {
    let (root, design) = find(&args)?;
    let (project, id) = (root.clone(), design.id.clone());
    let (artboard, title) = (
        args.text(ARTBOARD)?.to_owned(),
        args.text(TITLE)?.to_owned(),
    );
    rail::designs(|designs| designs.rename_artboard(project, id, artboard, title))?
        .map_err(Trouble::Refused)?;
    let (root, design) = find(&args)?;
    Ok(answer(data(&root, &design)?))
}

fn remove_artboard(args: Args<'_>) -> Outcome {
    let (root, design) = find(&args)?;
    let (project, id, artboard) = (
        root.clone(),
        design.id.clone(),
        args.text(ARTBOARD)?.to_owned(),
    );
    rail::designs(|designs| designs.remove_artboard(project, id, artboard))?
        .map_err(Trouble::Refused)?;
    let (root, design) = find(&args)?;
    Ok(answer(data(&root, &design)?))
}

/// A row or a column, if the call gave one.
fn count(args: &Args<'_>, arg: Arg) -> Result<Option<u32>, Trouble> {
    args.value(arg)
        .map(|value| {
            value
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| {
                    Trouble::Invalid(format!("{} must be a whole number from 0", arg.name))
                })
        })
        .transpose()
}

fn find(args: &Args<'_>) -> Result<(PathBuf, Design), Trouble> {
    let (root, entry) = tools::entry_kind(args, DESIGN, Kind::Design)?;
    let (project, id) = (root.clone(), entry.id.clone());
    let design = rail::designs(|designs| designs.read(project, id))?.ok_or_else(|| {
        Trouble::Refused(format!("design #{} is no longer available", entry.number))
    })?;
    Ok((root, design.into()))
}

fn relative_dir(root: &Path, design: &Design) -> Result<PathBuf, Trouble> {
    Ok(fs::Project::new(root)
        .design_dir(&design.id)
        .map_err(artifact::error::Error::from)?
        .strip_prefix(root)
        .map_err(|error| Trouble::Refused(error.to_string()))?
        .to_path_buf())
}

fn data(root: &Path, design: &Design) -> Result<Value, Trouble> {
    let dir = relative_dir(root, design)?;
    let artboards: Vec<_> = design
        .artboards
        .iter()
        .zip(design.cells())
        .map(|(artboard, cell)| {
            json!({
                "id": artboard.id, "title": artboard.title, "path": dir.join(artboard.path()),
                "row": cell.row, "column": cell.column,
            })
        })
        .collect();
    Ok(json!({
        "number": design.number, "id": design.id, "title": design.label(),
        "path": dir, "archived": design.archived, "labels": design.labels,
        "viewport": design.viewport,
        "artboards": artboards,
    }))
}

fn answer(value: Value) -> Answer {
    Answer::said(serde_json::to_string_pretty(&value).expect("design data serializes")).with(value)
}
