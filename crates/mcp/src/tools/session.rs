//! Talk to the agent sessions a project holds.

use crate::{
    rail::{self, Change},
    tool::{Answer, Arg, Args, Outcome, Tool, Trouble, Turn},
    tools::{HITS, PROJECT, QUERY, fields, project_of, root},
};
use artifact::{
    error::{Act, Error},
    kind::Kind,
    project::{Project as _, fs},
    reference::{self, Reference, Span, Target, Within},
    search::{self, Block, Query},
    session::{
        chat::{self, ChatItem, ToolStatus},
        mode::Mode,
        number::Number,
        record::Record,
    },
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc,
};

const SESSION: Arg = Arg {
    name: "session",
    about: "Where to send: @claude#3 for that session, or @claude for the agent's \
current session, a new one starting where it has none. #43 names a session made \
before agents numbered their own, and foo@claude an agent in another open project. \
Leave it out to send to `agent` instead.",
};

const AGENT: Arg = Arg {
    name: "agent",
    about: "The agent to send to, by its configured name or id: an agent \
identity's current session, its most recently used one, or a new session where it has \
none or is an installed program. Used only when `session` is left out.",
};

const MESSAGE: Arg = Arg {
    name: "message",
    about: "What to send, as the session's next prompt.",
};

/// The session to read or search, as a reference.
const READ: Arg = Arg {
    name: "session",
    about: "The session: its reference, such as @claude#3 or #43, optionally with \
turns (@claude#3:5 or @claude#3:5-7), and optionally in another open project \
(foo@claude#3:5-7), or as the link cydonia://foo@claude#3:5-7. @claude alone is the \
agent's current session.",
};

const SEARCHED: Arg = Arg {
    name: "session",
    about: "The session to search, such as @claude#3 or foo@claude#3, or \
@claude for the agent's current one. Leave it out to search every session in the project.",
};

const TURNS: Arg = Arg {
    name: "turns",
    about: "The turns to read, counted from 1: 5, or 5-7 for a run. Overrides \
turns written on the session reference. Without either, the last 3 turns.",
};

const FULL: Arg = Arg {
    name: "full",
    about: "Include thinking, tool output and agent process output. Off by \
default: each tool call is one line.",
};

const WAITED: Arg = Arg {
    name: "session",
    about: "The session to wait on, such as @claude#3, or @claude for the agent's \
current session.",
};

const TIMEOUT: Arg = Arg {
    name: "timeout",
    about: "Seconds to wait before answering that the session is still working. \
Keep it under your client's tool-call timeout.",
};

const TITLE: Arg = Arg {
    name: "title",
    about: "The session's new title.",
};

const REPLACE: Arg = Arg {
    name: "replace_user_title",
    about: "Replace a title the user gave the session. Set it only when the user \
asked for the rename.",
};

/// Turns read when none are asked for.
const LATEST: u64 = 3;

/// Characters of a hit's line shown, at most.
const SNIPPET: usize = 160;

/// Seconds `session_wait` waits when no timeout is given.
const WAIT: u64 = 50;

/// Seconds `session_wait` waits at most.
const WAIT_MOST: u64 = 1800;

pub static TOOLS: [Tool; 5] = [
    Tool {
        name: "session_send",
        description: "Send a message to another agent session, named by its reference \
        (@claude#3), or to an agent (@claude). An agent identity gets it in its current session, \
        queued behind a turn in flight, and a new session starts with it as the first prompt \
        only where the agent has none. Terminal agents launch a new CLI run with the initial \
        prompt; existing terminal runs cannot receive messages through this tool. \
        Returns the session's ID and its entry reference when available. The call returns \
        before the agent answers the prompt.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, MESSAGE]);
            super::optional(&mut schema, SESSION, "string");
            super::optional(&mut schema, AGENT, "string");
            let agents = rail::agents();
            if !agents.is_empty() {
                schema["properties"][AGENT.name] = json!({
                    "type": "string",
                    "enum": agents.iter().map(rail::Agent::key).collect::<Vec<_>>(),
                    "description": format!("{} Configured: {}.", AGENT.about, listed(&agents)),
                });
            }
            schema
        },
        writes: true,
        deletes: false,
        call: send,
    },
    Tool {
        name: "session_wait",
        description: "Wait until a session in the project has nothing in flight and nothing \
            queued, then answer the last message its agent wrote in its last turn, or why that \
            turn stopped. Use it after session_send to get another agent's answer. Answers \
            at once for a session already idle. When the timeout passes first, the session is \
            still working: call it again to keep waiting.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, WAITED]);
            super::defaulted(&mut schema, TIMEOUT, "integer", json!(WAIT));
            schema
        },
        writes: false,
        deletes: false,
        call: wait,
    },
    Tool {
        name: "session_read",
        description: "Read turns of a session by reference: #43:5-7, or the session and a \
            `turns` range. A turn is one message sent to the agent and everything it did in \
            answer. Reads archived sessions too. Without turns, the last 3.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, READ]);
            super::optional(&mut schema, TURNS, "string");
            super::optional(&mut schema, FULL, "boolean");
            schema
        },
        writes: false,
        deletes: false,
        call: read,
    },
    Tool {
        name: "session_search",
        description: "Find text in one session, or in every session of the project, archived \
            ones included. Answers each matching turn as a reference such as #43:5 with the \
            line it matched, ready for session_read.",
        schema: |bound| {
            let mut schema = fields(bound, &[PROJECT, QUERY]);
            schema["properties"][SEARCHED.name] =
                json!({ "type": "string", "description": SEARCHED.about });
            schema
        },
        writes: false,
        deletes: false,
        call: search,
    },
    Tool {
        name: "session_rename",
        description: "Retitle the session you are running in, when the work has moved past \
            its current title or the user asks. Refused when the user titled the session \
            themselves, unless replace_user_title is set because they asked for this rename.",
        schema: |bound| {
            let mut schema = fields(bound, &[TITLE]);
            super::optional(&mut schema, REPLACE, "boolean");
            schema
        },
        writes: true,
        deletes: false,
        call: rename,
    },
];

fn send(args: Args<'_>) -> Outcome {
    let project = root(&args)?;
    let message = args.text(MESSAGE)?;
    if message.trim().is_empty() {
        return Err(Trouble::Refused("message is empty".to_owned()));
    }
    // Sessions run in the app, and only for projects on the rail.
    super::on_the_rail(project)?;
    let signed = match sender(&args) {
        Some(from) => format!(
            "from {from}, which can wait on this turn and read your last message in it as your \
             answer\n\n{message}"
        ),
        None => message.to_owned(),
    };
    let message = signed.as_str();
    let Some(named) = args.maybe(SESSION) else {
        return start(project, args.maybe(AGENT), message);
    };
    if let Some(reference) = reference::parse(named)
        && let Target::Agent {
            handle,
            session: None,
        } = reference.target
    {
        let project = project_of(&args, &reference)?;
        let agent = rail::address(project.clone(), handle.to_owned())?;
        return start_on(project, agent.id, &agent.name, message);
    }
    let found = found(&args, named)?;
    if found.record.mode == Mode::Terminal {
        return Err(Trouble::Refused("Messages to terminal runs must be entered in the native CLI. Send to the agent, such as @claude, to reach its current session.".into()));
    }
    rail::send(found.record.id.clone(), message.to_owned())?;
    Ok(
        Answer::said(format!("sent to {} {}", found.number, found.title)).starting(Turn {
            session: found.record.id,
            number: found.number,
        }),
    )
}

fn wait(args: Args<'_>) -> Outcome {
    let project = root(&args)?;
    let named = args.text(WAITED)?;
    let seconds = match args.value(TIMEOUT) {
        None | Some(serde_json::Value::Null) => WAIT,
        Some(value) => value
            .as_u64()
            .filter(|seconds| *seconds > 0)
            .ok_or_else(|| {
                Trouble::Invalid("timeout must be a positive number of seconds".to_owned())
            })?
            .min(WAIT_MOST),
    };
    super::on_the_rail(project)?;
    let Found { number, record, .. } = found(&args, named)?;
    if args.session() == Some(record.id.as_str()) {
        return Err(Trouble::Refused(
            "a session cannot wait on itself".to_owned(),
        ));
    }
    if record.mode == Mode::Terminal {
        return Err(Trouble::Refused(format!(
            "{number} is a terminal run; its turns are not recorded, so there is nothing to wait on"
        )));
    }
    let Some(settled) = rail::wait(record.id, std::time::Duration::from_secs(seconds))? else {
        return Ok(Answer::said(format!(
            "{number} is still working after {seconds}s; call session_wait again to keep waiting"
        ))
        .with(json!({ "reference": number.to_string(), "settled": false })));
    };
    Ok(answered(&number, &settled))
}

/// What a settled session answers: the last message its agent wrote in its
/// last turn, or why that turn stopped. `session_wait`'s answer, and a session
/// task's result.
pub(crate) fn answered(number: &Number, settled: &protocol::session::Settled) -> Answer {
    let turn = format!("{number}:{}", settled.turn);
    let text = match (&settled.notice, &settled.answer) {
        (Some(notice), _) if settled.turn == 0 => format!("{number} has no turns: {notice}"),
        (None, _) if settled.turn == 0 => format!("{number} has no turns"),
        (Some(notice), Some(answer)) => format!("{turn} ended with: {notice}\n\n{answer}"),
        (Some(notice), None) => format!("{turn} ended with: {notice}"),
        (None, Some(answer)) => format!("{turn} answered:\n\n{answer}"),
        (None, None) => format!("{turn} ended without a message"),
    };
    Answer::said(text).with(json!({
        "reference": number.to_string(),
        "settled": true,
        "turn": settled.turn,
        "answer": settled.answer,
        "notice": settled.notice,
    }))
}

fn rename(args: Args<'_>) -> Outcome {
    let title = args.text(TITLE)?.trim();
    if title.is_empty() {
        return Err(Trouble::Invalid("title is empty".to_owned()));
    }
    let (Some(at), Some(record)) = (args.at(), args.session()) else {
        return Err(Trouble::Refused(
            "only a session can rename itself, and this caller is not one".to_owned(),
        ));
    };
    let filed = fs::Project::new(at)
        .session(record)
        .ok_or_else(|| Trouble::Refused("this session is not on disk yet".to_owned()))?;
    if let Some(name) = &filed.name
        && !args.boolean(REPLACE, false)?
    {
        return Err(Trouble::Refused(format!(
            "the user titled this session \"{name}\"; set replace_user_title only if they \
             asked for this rename"
        )));
    }
    rail::ask(Change::Rename {
        session: record.to_owned(),
        title: title.to_owned(),
    })?;
    Ok(Answer::said(format!("renamed to {title}")))
}

/// The calling session as a chip of the turn it is on,
/// `[cydonia://foo@claude#3:7](cydonia://foo@claude#3:7 "chip")`. Nothing for a caller
/// that is not a session, or one with no turn on disk yet.
fn sender(args: &Args<'_>) -> Option<String> {
    let link = turn_link(args)?;
    Some(format!("[{link}]({link} \"chip\")"))
}

/// The turn the calling session is on, `cydonia://foo@claude#3:7`. Nothing for a
/// caller that is not a session, or one with no turn on disk yet.
pub(crate) fn turn_link(args: &Args<'_>) -> Option<String> {
    let (at, record) = (args.at()?, args.session()?);
    let record = fs::Project::new(at).session(record)?;
    let turn = chat::turns(&record.items).len() as u64;
    let number = record.number?;
    let project = reference::project_name(at)?;
    (turn > 0).then(|| {
        number
            .reference(
                Some(&project),
                Some(Span {
                    from: turn,
                    to: turn,
                }),
            )
            .link()
    })
}

/// `message` to `agent`'s current session, or a new session on it seeded
/// with `message`.
fn start(project: &Path, agent: Option<&str>, message: &str) -> Outcome {
    let named = agent
        .ok_or_else(|| Trouble::Invalid("session or agent is required, as a string".to_owned()))?;
    let project = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let agents: Vec<_> = rail::agents()
        .into_iter()
        .filter(|agent| agent.in_project(&project))
        .collect();
    let agent = agents
        .iter()
        .find(|agent| agent.id.as_deref() == Some(named))
        .or_else(|| {
            agents
                .iter()
                .find(|agent| agent.name.eq_ignore_ascii_case(named))
        })
        .ok_or_else(|| {
            Trouble::Refused(match agents.is_empty() {
                true => format!("no agent named {named}, and cydonia has none configured"),
                false => format!("no agent named {named} — cydonia has {}", listed(&agents)),
            })
        })?;
    start_on(project, agent.key().to_owned(), &agent.name, message)
}

/// `message` to the agent whose key is `key`, called `name`, as [`rail::start`]
/// takes it.
fn start_on(project: PathBuf, key: String, name: &str, message: &str) -> Outcome {
    let started = rail::start(project, key, message.to_owned())?;
    let reference = started.number.as_ref().map(Number::to_string);
    let text = match &reference {
        Some(reference) if started.resumed => format!(
            "sent to {reference} (ID {}), {name}'s current session",
            started.id
        ),
        Some(reference) => format!("started session {reference} (ID {}) on {name}", started.id),
        None => format!(
            "started terminal run {} on {name} with the message as its initial prompt; its conversation is managed by the native CLI",
            started.id
        ),
    };
    let answer = Answer::said(text).with(json!({ "id": started.id, "reference": reference }));
    Ok(match started.number {
        Some(number) => answer.starting(Turn {
            session: started.id,
            number,
        }),
        None => answer,
    })
}

fn listed(agents: &[rail::Agent]) -> String {
    agents
        .iter()
        .map(|agent| {
            let kind = match agent.workspace {
                Some(_) => "agent identity",
                None => "installed program",
            };
            match &agent.id {
                Some(id) => format!("{} ({id}, {kind})", agent.name),
                None => format!("{} ({kind})", agent.name),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

// ── reading ──────────────────────────────────────────────────────

/// A session a reference names, read off disk.
struct Found {
    number: Number,
    title: String,
    record: Record,
    turns: Option<Span>,
}

impl Found {
    fn filed(
        store: &fs::Project,
        id: &str,
        number: Number,
        turns: Option<Span>,
    ) -> Result<Self, Trouble> {
        let record = store.session(id).ok_or_else(|| Error::Gone {
            named: format!("session {number}"),
        })?;
        Ok(Self {
            number,
            title: record.label().to_owned(),
            record,
            turns,
        })
    }
}

/// The session `named` refers to, in whichever project it names: for an agent
/// alone, its current one.
fn found(args: &Args<'_>, named: &str) -> Result<Found, Trouble> {
    let reference = reference::parse(named).ok_or_else(|| {
        Trouble::Invalid(format!(
            "{named} is not a session reference — write @claude, @claude#3, @claude#3:5-7, #43 or foo#43"
        ))
    })?;
    let (number, turns) = match reference.target {
        Target::Entry { number, within } => {
            reference::fits(named, Kind::Session, within)?;
            let turns = match within {
                Some(Within::Span(turns)) => Some(turns),
                _ => None,
            };
            (Number::project(number), turns)
        }
        Target::Agent {
            handle,
            session: Some((number, turns)),
        } => (Number::agent(handle, number), turns),
        Target::Agent {
            handle,
            session: None,
        } => {
            let project = project_of(args, &reference)?;
            let agent = rail::address(project.clone(), handle.to_owned())?;
            let (id, number) = agent.session.ok_or_else(|| {
                Trouble::Refused(format!(
                    "{named} has no current session: none that is unarchived and not a terminal run"
                ))
            })?;
            return Found::filed(&fs::Project::new(&project), &id, number, None);
        }
        Target::Card { .. } => {
            return Err(Trouble::Refused(format!(
                "{named} is a card, not a session"
            )));
        }
    };
    let project = project_of(args, &reference)?;
    // Resolved through the registry alone: listing the project's entries would
    // parse every session file to find one.
    let store = fs::Project::new(&project);
    let id = store
        .resolve_session(&number)
        .map_err(|e| Error::failed("this project's entries", Act::Read, e))?;
    let Some(id) = id else {
        if number.agent.is_none()
            && let Ok(entry) = super::entry_numbered(&project, number.n, named)
        {
            return Err(Trouble::Refused(format!(
                "{named} is a {}, not a session",
                entry.kind
            )));
        }
        return Err(Error::NotFound {
            what: "session",
            named: number.to_string(),
        }
        .into());
    };
    Found::filed(&store, &id, number, turns)
}

fn read(args: Args<'_>) -> Outcome {
    let named = args.text(READ)?;
    let full = args.boolean(FULL, false)?;
    let found = found(&args, named)?;
    if found.record.mode == Mode::Terminal {
        return Ok(Answer::said(format!(
            "{} {} is a native terminal session; structured turns are not recorded.",
            found.number, found.title
        )));
    }
    let asked = match args.maybe(TURNS) {
        Some(turns) => Some(range(turns)?),
        None => found.turns,
    };
    let turns = chat::turns(&found.record.items);
    let count = turns.len() as u64;
    if count == 0 {
        return Ok(Answer::said(format!(
            "{} {} has no turns yet",
            found.number, found.title
        )));
    }
    let run = asked.unwrap_or(Span {
        from: count.saturating_sub(LATEST - 1).max(1),
        to: count,
    });
    if run.from > count {
        return Err(Trouble::Refused(format!(
            "{} has {count} turns, so there is no turn {}",
            found.number, run.from
        )));
    }
    let run = Span {
        from: run.from,
        to: run.to.min(count),
    };
    let number = &found.number;
    let mut text = format!("{number} {} — turns {run} of {count}", found.title);
    for turn in run.from..=run.to {
        let items = &found.record.items[turns[turn as usize - 1].clone()];
        text.push_str(&format!("\n\n## {number}:{turn}\n"));
        for item in items {
            if let Some(line) = rendered(item, full) {
                text.push('\n');
                text.push_str(&line);
            }
        }
    }
    Ok(Answer::said(text).with(json!({
        "session": number.to_string(),
        "title": found.title,
        "turns": { "from": run.from, "to": run.to },
        "count": count,
    })))
}

/// One item as the model reads it, or nothing for what is left out unless
/// `full` is asked for.
fn rendered(item: &ChatItem, full: bool) -> Option<String> {
    Some(match item {
        ChatItem::User(text) => format!("user: {text}"),
        ChatItem::Agent(text) => format!("agent: {text}"),
        ChatItem::Thinking { text, .. } => {
            if !full {
                return None;
            }
            format!("thinking: {text}")
        }
        ChatItem::Tool {
            label,
            status,
            output,
            ..
        } => {
            let status = match status {
                ToolStatus::Running => "running",
                ToolStatus::Success => "ok",
                ToolStatus::Failure => "failed",
            };
            match full && !output.is_empty() {
                true => format!("tool: {label} — {status}\n{output}"),
                false => format!("tool: {label} — {status}"),
            }
        }
        // The tool item before it says the same.
        ChatItem::App(_) => return None,
        ChatItem::Notice { text, .. } => format!("notice: {text}"),
        ChatItem::Process { command, output } => {
            if !full {
                return None;
            }
            format!("process: {command}\n{output}")
        }
    })
}

/// `5` or `5-7`, read the way a reference writes its turns.
fn range(text: &str) -> Result<Span, Trouble> {
    match reference::parse(&format!("#1:{text}")) {
        Some(Reference {
            target:
                Target::Entry {
                    within: Some(Within::Span(turns)),
                    ..
                },
            ..
        }) => Ok(turns),
        _ => Err(Trouble::Invalid(format!(
            "turns must be a turn such as 5, or a run such as 5-7 — not {text}"
        ))),
    }
}

// ── searching ────────────────────────────────────────────────────

fn search(args: Args<'_>) -> Outcome {
    let query = Query::literal(args.text(QUERY)?)
        .ok_or_else(|| Trouble::Refused("query is empty".to_owned()))?;
    let (hits, store) = match args.maybe(SEARCHED) {
        Some(named) => {
            let found = found(&args, named)?;
            let (tx, rx) = mpsc::channel();
            search::one(&found.record, &query, &tx);
            drop(tx);
            (rx.into_iter().collect(), Searched::One(Box::new(found)))
        }
        None => {
            let root = root(&args)?;
            (
                rail::search(root, &[Kind::Session], &query)?,
                Searched::All(fs::Project::new(root)),
            )
        }
    };
    // The first line matched in each turn, per session.
    let mut lines: BTreeMap<String, BTreeMap<usize, String>> = BTreeMap::new();
    for hit in hits {
        let Block::Chat(at) = hit.block else {
            continue;
        };
        lines
            .entry(hit.item.id)
            .or_default()
            .entry(at)
            .or_insert(hit.line);
    }
    let mut sessions: Vec<(Number, Record, BTreeMap<usize, String>)> = match store {
        Searched::One(found) => lines
            .remove(&found.record.id)
            .map(|at| (found.number, found.record, at))
            .into_iter()
            .collect(),
        Searched::All(store) => lines
            .into_iter()
            .filter_map(|(id, at)| {
                let record = store.session(&id)?;
                Some((record.number.clone()?, record, at))
            })
            .collect(),
    };
    sessions.sort_by(|(a, ..), (b, ..)| a.cmp(b));
    let mut hits = Vec::new();
    let mut more = false;
    'sessions: for (number, record, at) in sessions {
        let title = record.label().to_owned();
        for (turn, items) in chat::turns(&record.items).into_iter().enumerate() {
            let Some(line) = at.range(items).next().map(|(_, line)| line) else {
                continue;
            };
            if hits.len() == HITS {
                more = true;
                break 'sessions;
            }
            hits.push(json!({
                "reference": format!("{number}:{}", turn + 1),
                "title": title,
                "line": snippet(line),
            }));
        }
    }
    if hits.is_empty() {
        return Ok(
            Answer::said(format!("nothing matches {}", query.text())).with(json!({ "hits": [] }))
        );
    }
    let mut text = hits
        .iter()
        .map(|hit| {
            format!(
                "{} {} — {}",
                hit["reference"].as_str().unwrap_or_default(),
                hit["title"].as_str().unwrap_or_default(),
                hit["line"].as_str().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if more {
        text.push_str(&format!(
            "\n… more than {HITS} turns match; narrow the query or name a session"
        ));
    }
    Ok(Answer::said(text).with(json!({ "hits": hits, "more": more })))
}

/// What a search looked through: one named session, or the whole project.
enum Searched {
    One(Box<Found>),
    All(fs::Project),
}

pub(crate) fn snippet(line: &str) -> String {
    artifact::text::clip(line, SNIPPET)
}
