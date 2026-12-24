//! The user's own MCP servers: how they stand, and asking for one more.

use crate::{
    rail::{self, Standing, Suggested},
    tool::{Answer, Arg, Args, Outcome, Tool},
    tools::fields,
};
use serde_json::json;
use std::path::Path;

const NAME: Arg = Arg {
    name: "name",
    about: "What to call it: letters, digits, - and _.",
};
const URL: Arg = Arg {
    name: "url",
    about: "Its MCP address, such as http://127.0.0.1:3000/mcp.",
};

pub static TOOLS: [Tool; 3] = [
    Tool {
        name: "mcp_servers",
        description: "The user's MCP servers in Cydonia: each one's name, host, how many tools \
            it has, or why it is not connected. Signing in to one, turning it on or off, \
            changing it and removing it are the user's, in Settings › MCP.",
        schema: |_| fields(false, &[]),
        writes: false,
        deletes: false,
        call: |args| list(args, false),
    },
    Tool {
        name: "mcp_refresh",
        description: "Connect to the user's MCP servers again and answer how each stands, and \
            have this session given their tools as they are now, from the next message on. The \
            conversation is kept. For a server you just changed or restarted; one the user adds \
            reaches this session with no call of this.",
        schema: |_| fields(false, &[]),
        writes: false,
        deletes: false,
        call: |args| list(args, true),
    },
    Tool {
        name: "mcp_add",
        description: "Suggest an MCP server to the user. Cydonia opens its Add MCP server dialog \
            with the name and address filled in, and the user decides: this answers once the \
            dialog is up, not whether it was added. The server must be running. For one that \
            takes a key, tell the user which header it goes in; never ask for the key.",
        schema: |_| fields(false, &[NAME, URL]),
        writes: true,
        deletes: false,
        call: add,
    },
];

fn list(args: Args<'_>, refresh: bool) -> Outcome {
    let session = args.session().filter(|_| refresh).map(str::to_owned);
    let held = rail::servers(args.at().map(Path::to_path_buf), session)?;
    let mut lines: Vec<String> = held
        .servers
        .iter()
        .map(|server| {
            let host = match &server.host {
                Some(host) => format!(" at {host}"),
                None => String::new(),
            };
            let stands = match &server.standing {
                Standing::Off => "turned off by the user".to_owned(),
                Standing::Connecting => "still connecting".to_owned(),
                Standing::Connected { tools: 1 } => "connected, 1 tool".to_owned(),
                Standing::Connected { tools } => format!("connected, {tools} tools"),
                Standing::SignIn => "needs the user to sign in, in Settings › MCP".to_owned(),
                Standing::Failed(why) => format!("not connected: {why}"),
            };
            format!("- {}{host}: {stands}", server.name)
        })
        .collect();
    if lines.is_empty() {
        lines.push("the user has added no MCP servers".to_owned());
    }
    if refresh {
        lines.push(
            match held.reopens {
                true => "This session gets their tools as they are now from the next message on.",
                false => {
                    "This session keeps the tools it started with: its agent cannot be given \
                     others while it runs. A new session gets them as they are now."
                }
            }
            .to_owned(),
        );
    }
    let servers: Vec<_> = held
        .servers
        .iter()
        .map(|server| {
            let (status, tools) = match &server.standing {
                Standing::Off => ("off", None),
                Standing::Connecting => ("connecting", None),
                Standing::Connected { tools } => ("connected", Some(tools)),
                Standing::SignIn => ("sign_in", None),
                Standing::Failed(_) => ("failed", None),
            };
            json!({ "name": server.name, "host": server.host, "status": status, "tools": tools })
        })
        .collect();
    let mut about = json!({ "servers": servers });
    if refresh {
        about["refreshes"] = json!(held.reopens);
    }
    Ok(Answer::said(lines.join("\n")).with(about))
}

fn add(args: Args<'_>) -> Outcome {
    let (name, url) = (args.text(NAME)?.to_owned(), args.text(URL)?.to_owned());
    let text = match rail::suggest(args.session().map(str::to_owned), name, url)? {
        Suggested::Asked => {
            "the dialog is open with it filled in, for the user to add or cancel. Once it is \
             added, its tools reach this session with the user's next message"
                .to_owned()
        }
        Suggested::Held {
            name,
            enabled: true,
        } => format!("the user has it already, as {name}; mcp_servers says how it stands"),
        Suggested::Held {
            name,
            enabled: false,
        } => format!("the user has it already, as {name}, and turned it off in Settings › MCP"),
    };
    Ok(Answer::said(text))
}
