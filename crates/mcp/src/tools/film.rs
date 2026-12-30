use crate::{
    rail,
    tool::{Answer, Arg, Args, Outcome, Tool, Trouble},
    tools::{self, PROJECT},
};
use artifact::{
    film::{
        self, Film, NewShot, ShotChange,
        caption::NewCaption,
        media,
        sound::{self, Sound, SoundChange},
    },
    kind::Kind,
    project::{Project as _, fs},
    web::Viewport,
};
use protocol::window::MAX_FRAMES;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const FILM: Arg = Arg {
    name: "film",
    about: "The film's stable project reference, such as #12.",
};
const SHOT: Arg = Arg {
    name: "shot",
    about: "Shot id from film_read.",
};
const TITLE: Arg = Arg {
    name: "title",
    about: "The name to show.",
};
const LINE: Arg = Arg {
    name: "line",
    about: "What the shot is for, in a sentence.",
};
const SECONDS: Arg = Arg {
    name: "seconds",
    about: "How long the shot plays, such as 4 or 2.5.",
};
const PLACE: Arg = Arg {
    name: "place",
    about: "Its place in the order, from 1. Last where it is left out or past the end.",
};
const SIZE: Arg = Arg {
    name: "size",
    about: "widescreen (1920 × 1080), portrait (1080 × 1350), square (1080 × 1080) or story (1080 × 1920).",
};
const FITTED: Arg = Arg {
    name: "fitted",
    about: "Set once the shot's page is laid out for the film's size as it is now.",
};
const NOTE: Arg = Arg {
    name: "note",
    about: "What is different in the new take, in a few words, such as Cards land one at a time.",
};
const NEW_TAKE: Arg = Arg {
    name: "new_take",
    about: "Draw the shot named as it is in its new take.",
};
const TIME: Arg = Arg {
    name: "time",
    about: "Seconds into the film, or into the shot where one is named, for one frame.",
};
const COUNT: Arg = Arg {
    name: "count",
    about: "How many frames a shot's sheet holds, from its first to its last.",
};

const CAPTIONS: Arg = Arg {
    name: "captions",
    about: "Every caption of the shot, in order. Empty takes them off.",
};
const KIND: Arg = Arg {
    name: "kind",
    about: "voice or effect, which are in a shot, or music, which is the film's.",
};
const FILE: Arg = Arg {
    name: "file",
    about: "The file's name in sounds_path from film_read, where it must be already. WAV, MP3 or M4A.",
};
const SOUND: Arg = Arg {
    name: "sound",
    about: "Sound id from film_read.",
};
const START: Arg = Arg {
    name: "start",
    about: "Seconds into its shot it starts, or into the film for music.",
};
const LENGTH: Arg = Arg {
    name: "seconds",
    about: "How long it plays. To the end of its file where it is left out. Cut at the end of its shot, or of the film for music.",
};
const VOLUME: Arg = Arg {
    name: "volume",
    about: "Percent of the file's own level, from 0 to 200.",
};
const UNDER_VOICE: Arg = Arg {
    name: "under_voice",
    about: "Its volume while a voice is on, for music that is softer under one.",
};

/// The frames of a shot's sheet where a call names no count.
const SHEET: u64 = 9;
/// A frame at 30 a second, in milliseconds.
const FRAME: u32 = 33;

pub static TOOLS: [Tool; 16] = [
    Tool {
        name: "film_add",
        description: "Create a film: shots in order, each an HTML page Cydonia draws for a given time. Widescreen unless a size is given.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, TITLE]);
            offer_size(&mut schema);
            schema
        },
        writes: true,
        deletes: false,
        call: add,
    },
    Tool {
        name: "film_list",
        description: "List the project's films and their stable references.",
        schema: |bound| tools::fields(bound, &[PROJECT]),
        writes: false,
        deletes: false,
        call: list,
    },
    Tool {
        name: "film_read",
        description: "Read a film's size, length, sounds and shots, and the files the user dropped into it with what uses each. A shot has its id, title, line, start, length, captions and page path, and those of a new take being made of it.",
        schema: |bound| tools::fields(bound, &[PROJECT, FILM]),
        writes: false,
        deletes: false,
        call: read,
    },
    Tool {
        name: "film_copy",
        description: "Make a second film out of one, at another size, with its own copy of every shot, caption and sound. The first stays as it is.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, TITLE, SIZE]);
            offer_size(&mut schema);
            schema
        },
        writes: true,
        deletes: false,
        call: copy,
    },
    Tool {
        name: "film_set_size",
        description: "Change the size of a film. Its shots stay laid out for the size they were made at, scaled to cover the new one and cropped, until each is laid out again and marked fitted.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, SIZE]);
            offer_size(&mut schema);
            schema
        },
        writes: true,
        deletes: false,
        call: set_size,
    },
    Tool {
        name: "film_add_shot",
        description: "Add a shot and return its project-relative index.html path. Write the shot's page and its assets in that directory.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, TITLE]);
            tools::required(&mut schema, SECONDS, "number");
            tools::optional(&mut schema, LINE, "string");
            tools::optional(&mut schema, PLACE, "integer");
            schema
        },
        writes: true,
        deletes: false,
        call: add_shot,
    },
    Tool {
        name: "film_change_shot",
        description: "Change a shot's title, line or length, or mark it laid out for the film's size. Where a new take is being made, the length and the mark are the new take's. What is left out stays as it is.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, SHOT]);
            tools::optional(&mut schema, TITLE, "string");
            tools::optional(&mut schema, LINE, "string");
            tools::optional(&mut schema, SECONDS, "number");
            tools::optional(&mut schema, FITTED, "boolean");
            schema
        },
        writes: true,
        deletes: false,
        call: change_shot,
    },
    Tool {
        name: "film_move_shot",
        description: "Move a shot to another place in the film's order.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, SHOT]);
            tools::required(&mut schema, PLACE, "integer");
            schema
        },
        writes: true,
        deletes: false,
        call: move_shot,
    },
    Tool {
        name: "film_remake_shot",
        description: "Start a new take of a shot the user has seen, to change it while the old one goes on playing. Returns the path of the new take's page, a copy of the old one to edit. Offer it with film_offer_take once it is right.",
        schema: |bound| tools::fields(bound, &[PROJECT, FILM, SHOT]),
        writes: true,
        deletes: false,
        call: remake_shot,
    },
    Tool {
        name: "film_offer_take",
        description: "Show the user a shot's new take beside the old one, to keep one of them. The other's files are then deleted.",
        schema: |bound| tools::fields(bound, &[PROJECT, FILM, SHOT, NOTE]),
        writes: true,
        deletes: false,
        call: offer_take,
    },
    Tool {
        name: "film_set_captions",
        description: "Set the words shown over the bottom of a shot's picture, and when. The film draws them: leave them out of the shot's page.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, SHOT]);
            tools::required(&mut schema, CAPTIONS, "array");
            schema["properties"][CAPTIONS.name]["items"] = json!({
                "type": "object",
                "properties": {
                    "words": {"type": "string"},
                    "start": {"type": "number", "description": "Seconds into the shot."},
                    "end": {"type": "number", "description": "Seconds into the shot."},
                },
                "required": ["words", "start", "end"],
            });
            schema
        },
        writes: true,
        deletes: false,
        call: set_captions,
    },
    Tool {
        name: "film_add_sound",
        description: "Play a sound file with a shot, or music with the film. Put the file in the film's sounds_path first.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, KIND, FILE]);
            schema["properties"][KIND.name]["enum"] = json!(sound::Kind::ALL.map(sound::Kind::key));
            tools::optional(&mut schema, SHOT, "string");
            tools::defaulted(&mut schema, START, "number", json!(0));
            tools::optional(&mut schema, LENGTH, "number");
            tools::defaulted(&mut schema, VOLUME, "integer", json!(100));
            tools::optional(&mut schema, UNDER_VOICE, "integer");
            schema
        },
        writes: true,
        deletes: false,
        call: add_sound,
    },
    Tool {
        name: "film_change_sound",
        description: "Change when a sound plays or how loud it is. What is left out stays as it is.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM, SOUND]);
            tools::optional(&mut schema, START, "number");
            tools::optional(&mut schema, LENGTH, "number");
            tools::optional(&mut schema, VOLUME, "integer");
            tools::optional(&mut schema, UNDER_VOICE, "integer");
            schema
        },
        writes: true,
        deletes: false,
        call: change_sound,
    },
    Tool {
        name: "film_remove_sound",
        description: "Take a sound out of the film. Its file stays in the film's sounds.",
        schema: |bound| tools::fields(bound, &[PROJECT, FILM, SOUND]),
        writes: true,
        deletes: false,
        call: remove_sound,
    },
    Tool {
        name: "film_remove_shot",
        description: "Remove a shot from the film with its captions and sounds, and its directory with its files.",
        schema: |bound| tools::fields(bound, &[PROJECT, FILM, SHOT]),
        writes: true,
        deletes: true,
        call: remove_shot,
    },
    Tool {
        name: "film_frames",
        description: "See a film as it plays: one frame at a time, or a sheet of frames across a shot, left to right and top to bottom. Answers why a shot did not draw.",
        schema: |bound| {
            let mut schema = tools::fields(bound, &[PROJECT, FILM]);
            tools::optional(&mut schema, TIME, "number");
            tools::optional(&mut schema, SHOT, "string");
            tools::defaulted(&mut schema, COUNT, "integer", json!(SHEET));
            tools::optional(&mut schema, NEW_TAKE, "boolean");
            schema["properties"][COUNT.name]["minimum"] = json!(2);
            schema["properties"][COUNT.name]["maximum"] = json!(MAX_FRAMES);
            schema
        },
        writes: false,
        deletes: false,
        call: frames,
    },
];

fn add(args: Args<'_>) -> Outcome {
    let root = tools::root(&args)?;
    let size = args.maybe(SIZE).map(sized).transpose()?;
    let (project, title) = (root.to_path_buf(), args.text(TITLE)?.to_owned());
    let film = rail::films(|films| {
        let film = films.create(project.clone(), title)?;
        match size {
            None => Ok(film),
            Some(size) => {
                films.set_size(project.clone(), film.id.clone(), size);
                Ok(films.read(project, film.id.clone()).unwrap_or(film))
            }
        }
    })?
    .map_err(Trouble::Refused)?;
    answer(root, &film.into())
}

fn list(args: Args<'_>) -> Outcome {
    let root = tools::root(&args)?;
    let project = root.to_path_buf();
    let films = rail::films(|films| films.list(project))?
        .map_err(Trouble::Refused)?
        .into_iter()
        .map(|film| data(root, &film.into()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(said(json!({ "films": films })))
}

fn read(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    answer(&root, &film)
}

fn copy(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let size = sized(args.text(SIZE)?)?;
    let (project, title) = (root.clone(), args.text(TITLE)?.to_owned());
    let copied = rail::films(|films| films.copy(project, film.id, title, size))?
        .map_err(Trouble::Refused)?;
    answer(&root, &copied.into())
}

fn set_size(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let size = sized(args.text(SIZE)?)?;
    let (project, id) = (root.clone(), film.id.clone());
    rail::films(|films| films.set_size(project, id, size))?;
    read(args)
}

fn add_shot(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let shot = NewShot {
        title: args.text(TITLE)?.to_owned(),
        line: args.maybe(LINE).unwrap_or_default().to_owned(),
        length: milliseconds(&args, SECONDS)?
            .ok_or_else(|| Trouble::Invalid("seconds is required, as a number".into()))?,
    };
    let at = place(&args)?;
    let (project, id) = (root.clone(), film.id.clone());
    let shot =
        rail::films(|films| films.add_shot(project, id, shot, at))?.map_err(Trouble::Refused)?;
    read_shot(&args, &shot.id)
}

/// Shot `id` of the film a call names, as [`data`] has it.
fn read_shot(args: &Args<'_>, id: &str) -> Outcome {
    let (root, film) = find(args)?;
    let read = data(&root, &film)?;
    let shot = read["shots"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|held| held["id"] == id)
        .cloned()
        .ok_or_else(|| Trouble::Refused(format!("shot {id} was removed")))?;
    Ok(said(shot))
}

fn remake_shot(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let shot = args.text(SHOT)?.to_owned();
    let made =
        rail::films(|films| films.remake_shot(root, film.id, shot))?.map_err(Trouble::Refused)?;
    read_shot(&args, &made.id)
}

fn offer_take(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let shot = args.text(SHOT)?.to_owned();
    let (named, note) = (shot.clone(), args.text(NOTE)?.to_owned());
    rail::films(|films| films.offer_take(root, film.id, shot, note))?.map_err(Trouble::Refused)?;
    read_shot(&args, &named)
}

fn change_shot(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let change = ShotChange {
        title: args.maybe(TITLE).map(str::to_owned),
        line: args.maybe(LINE).map(str::to_owned),
        length: milliseconds(&args, SECONDS)?,
        fitted: args.boolean(FITTED, false)?,
        timed: args.value(SECONDS).is_some(),
    };
    if change == ShotChange::default() {
        return Err(Trouble::Invalid(
            "give a title, a line, seconds or fitted to change".into(),
        ));
    }
    let shot = args.text(SHOT)?.to_owned();
    rail::films(|films| films.change_shot(root, film.id, shot, change))?
        .map_err(Trouble::Refused)?;
    read(args)
}

fn move_shot(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let to = place(&args)?
        .ok_or_else(|| Trouble::Invalid("place is required, as a whole number from 1".into()))?;
    let shot = args.text(SHOT)?.to_owned();
    rail::films(|films| films.move_shot(root, film.id, shot, to))?.map_err(Trouble::Refused)?;
    read(args)
}

fn set_captions(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let shot = args.text(SHOT)?.to_owned();
    let invalid = || Trouble::Invalid("captions must be a list of {words, start, end}".into());
    let captions = args
        .value(CAPTIONS)
        .and_then(Value::as_array)
        .ok_or_else(invalid)?
        .iter()
        .map(|caption| {
            let time = |name: &str| ms(&caption[name]);
            Some(NewCaption {
                words: caption["words"].as_str()?.to_owned(),
                start: time("start")?,
                end: time("end")?,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(invalid)?;
    let named = shot.clone();
    rail::films(|films| films.set_captions(root, film.id, shot, captions))?
        .map_err(Trouble::Refused)?;
    read_shot(&args, &named)
}

fn add_sound(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let kind = args.text(KIND)?;
    let kind = sound::Kind::ALL
        .into_iter()
        .find(|held| held.key() == kind)
        .ok_or_else(|| Trouble::Invalid(format!("{kind} is not a kind: {}", KIND.about)))?;
    let start = milliseconds(&args, START)?.unwrap_or(0);
    let sound = Sound {
        id: String::new(),
        kind,
        file: args.text(FILE)?.to_owned(),
        shot: args.maybe(SHOT).map(str::to_owned),
        start,
        end: milliseconds(&args, LENGTH)?.map(|length| start.saturating_add(length)),
        volume: percent(&args, VOLUME)?.unwrap_or(100),
        under_voice: percent(&args, UNDER_VOICE)?,
    };
    rail::films(|films| films.add_sound(root, film.id, sound))?.map_err(Trouble::Refused)?;
    read(args)
}

fn change_sound(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let id = args.text(SOUND)?.to_owned();
    let held = film
        .sound(&id)
        .ok_or_else(|| Trouble::Refused(format!("no sound {id} in this film")))?;
    let start = milliseconds(&args, START)?;
    let from = start.unwrap_or(held.start);
    // Moved, it plays for as long as it did.
    let length = milliseconds(&args, LENGTH)?.or(held.end.map(|end| end - held.start));
    let change = SoundChange {
        start,
        end: length.map(|length| from.saturating_add(length)),
        volume: percent(&args, VOLUME)?,
        under_voice: percent(&args, UNDER_VOICE)?,
    };
    rail::films(|films| films.change_sound(root, film.id, id, change))?
        .map_err(Trouble::Refused)?;
    read(args)
}

fn remove_sound(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let id = args.text(SOUND)?.to_owned();
    if !rail::films(|films| films.remove_sound(root, film.id, id.clone()))? {
        return Err(Trouble::Refused(format!("no sound {id} in this film")));
    }
    read(args)
}

fn remove_shot(args: Args<'_>) -> Outcome {
    let (root, film) = find(&args)?;
    let shot = args.text(SHOT)?.to_owned();
    rail::films(|films| films.remove_shot(root, film.id, shot))?.map_err(Trouble::Refused)?;
    read(args)
}

fn frames(args: Args<'_>) -> Outcome {
    let (root, mut film) = find(&args)?;
    let time = milliseconds(&args, TIME)?;
    let trying = match args.boolean(NEW_TAKE, false)? {
        true => Some(args.text(SHOT)?.to_owned()),
        false => None,
    };
    if let Some(shot) = &trying {
        film = film
            .trying(shot)
            .ok_or_else(|| Trouble::Refused(format!("shot {shot} has no new take")))?;
    }
    let shot = args
        .maybe(SHOT)
        .map(|id| {
            film.shots
                .iter()
                .position(|shot| shot.id == id)
                .map(|ix| (film.start(ix), film.shots[ix].length))
                .ok_or_else(|| Trouble::Refused(format!("no shot {id} in this film")))
        })
        .transpose()?;
    let (start, length) = shot.unwrap_or((0, film.length()));
    let last = length.saturating_sub(FRAME);
    let at = match (time, shot) {
        (Some(time), _) if time > length => {
            return Err(Trouble::Refused(format!(
                "time is past the end, at {} seconds",
                seconds(length)
            )));
        }
        (Some(time), _) => vec![start + time.min(last)],
        (None, Some(_)) => {
            let count = match args.value(COUNT) {
                None => SHEET,
                Some(count) => count
                    .as_u64()
                    .filter(|count| (2..=MAX_FRAMES as u64).contains(count))
                    .ok_or_else(|| {
                        Trouble::Invalid(format!(
                            "count must be a whole number from 2 to {MAX_FRAMES}"
                        ))
                    })?,
            } as u32;
            (0..count)
                .map(|ix| start + last * ix / (count - 1))
                .collect()
        }
        (None, None) => {
            return Err(Trouble::Invalid(
                "give a time for one frame, or a shot for a sheet of it".into(),
            ));
        }
    };
    rail::frames(
        tools::on_the_rail(&root)?.to_path_buf(),
        film.id,
        trying,
        at,
    )
}

/// Offer [`SIZE`], the films' sizes as the schema's `enum`.
fn offer_size(schema: &mut Value) {
    let sizes: Vec<_> = Viewport::FILMS.into_iter().filter_map(key).collect();
    schema["properties"][SIZE.name] = json!({
        "type": "string", "description": SIZE.about, "enum": sizes,
    });
}

/// What `size` is called in a call.
fn key(size: Viewport) -> Option<String> {
    size.name().map(str::to_lowercase)
}

fn sized(named: &str) -> Result<Viewport, Trouble> {
    Viewport::FILMS
        .into_iter()
        .find(|size| key(*size).as_deref() == Some(named))
        .ok_or_else(|| Trouble::Invalid(format!("{named} is not a size: {}", SIZE.about)))
}

/// The seconds a call gave as `arg`, in milliseconds.
fn milliseconds(args: &Args<'_>, arg: Arg) -> Result<Option<u32>, Trouble> {
    args.value(arg)
        .map(|value| {
            ms(value)
                .ok_or_else(|| Trouble::Invalid(format!("{} must be a number from 0", arg.name)))
        })
        .transpose()
}

/// Seconds as a call spells them, in milliseconds.
fn ms(value: &Value) -> Option<u32> {
    let milliseconds = (value.as_f64()? * 1000.).round();
    (0. ..=f64::from(u32::MAX))
        .contains(&milliseconds)
        .then_some(milliseconds as u32)
}

/// The volume a call gave as `arg`.
fn percent(args: &Args<'_>, arg: Arg) -> Result<Option<u32>, Trouble> {
    args.value(arg)
        .map(|value| {
            value
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value <= sound::LOUDEST)
                .ok_or_else(|| {
                    Trouble::Invalid(format!(
                        "{} must be a whole number from 0 to {}",
                        arg.name,
                        sound::LOUDEST
                    ))
                })
        })
        .transpose()
}

fn seconds(milliseconds: u32) -> f64 {
    f64::from(milliseconds) / 1000.
}

/// The place a call gave, from 0.
fn place(args: &Args<'_>) -> Result<Option<usize>, Trouble> {
    args.value(PLACE)
        .map(|value| {
            value
                .as_u64()
                .and_then(|place| usize::try_from(place).ok()?.checked_sub(1))
                .ok_or_else(|| Trouble::Invalid("place must be a whole number from 1".into()))
        })
        .transpose()
}

fn find(args: &Args<'_>) -> Result<(PathBuf, Film), Trouble> {
    let (root, entry) = tools::entry_kind(args, FILM, Kind::Film)?;
    let (project, id) = (root.clone(), entry.id.clone());
    let film = rail::films(|films| films.read(project, id))?.ok_or_else(|| {
        Trouble::Refused(format!("film #{} is no longer available", entry.number))
    })?;
    Ok((root, film.into()))
}

fn data(root: &Path, film: &Film) -> Result<Value, Trouble> {
    let store = fs::Project::new(root);
    let dir = store
        .film_dir(&film.id)
        .map_err(artifact::error::Error::from)?
        .strip_prefix(root)
        .map_err(|error| Trouble::Refused(error.to_string()))?
        .to_path_buf();
    let shots: Vec<_> = film
        .shots
        .iter()
        .enumerate()
        .map(|(ix, shot)| {
            let mut read = json!({
                "id": shot.id, "place": ix + 1, "title": shot.title, "line": shot.line,
                "starts": seconds(film.start(ix)), "seconds": seconds(shot.length),
                "path": dir.join(shot.path()), "fitted": shot.take.size == film.size,
            });
            let captions: Vec<_> = film
                .captions
                .iter()
                .filter(|caption| caption.shot == shot.id)
                .map(|caption| {
                    json!({
                        "words": caption.words,
                        "start": seconds(caption.start), "end": seconds(caption.end),
                    })
                })
                .collect();
            if !captions.is_empty() {
                read["captions"] = json!(captions);
            }
            if shot.take.length != shot.length {
                read["page_seconds"] = json!(seconds(shot.take.length));
            }
            if let Some(next) = &shot.next {
                read["new_take"] = json!({
                    "path": dir.join(shot.dir_of(next)).join(film::INDEX),
                    "seconds": seconds(next.length), "fitted": next.size == film.size,
                    "offered": next.note,
                });
            }
            read
        })
        .collect();
    let sounds: Vec<_> = film
        .sounds
        .iter()
        .map(|sound| {
            json!({
                "id": sound.id, "kind": sound.kind.key(), "file": sound.file, "shot": sound.shot,
                "start": seconds(sound.start),
                "seconds": sound.end.map(|end| seconds(end - sound.start)),
                "volume": sound.volume, "under_voice": sound.under_voice,
            })
        })
        .collect();
    let files: Vec<_> = store
        .film_files(film)
        .iter()
        .map(|file| {
            let mut read = json!({ "path": dir.join(file.path()), "kind": file.kind.key() });
            match file.kind {
                media::Kind::Sound => {
                    let placed = film.sounds.iter().filter(|sound| sound.file == file.name);
                    read["sounds"] = placed.map(|sound| sound.id.as_str()).collect();
                }
                _ => read["shots"] = json!(file.shots),
            }
            read
        })
        .collect();
    Ok(json!({
        "sounds_path": dir.join(sound::DIR), "sounds": sounds, "files": files,
        "number": film.number, "id": film.id, "title": film.label(),
        "archived": film.archived, "labels": film.labels,
        "size": key(film.size), "width": film.size.width, "height": film.size.height,
        "seconds": seconds(film.length()), "shots": shots,
    }))
}

fn answer(root: &Path, film: &Film) -> Outcome {
    Ok(said(data(root, film)?))
}

fn said(value: Value) -> Answer {
    Answer::said(serde_json::to_string_pretty(&value).expect("film data serializes")).with(value)
}
