//! Shared instructions and built-in resources, independent of agent transports.

pub mod resources;

use std::path::Path;

const WORKSPACE: &str = include_str!("../instructions/workspace.md");
const ARTIFACTS: &str = include_str!("../instructions/artifacts.md");

pub fn workspace() -> &'static str {
    WORKSPACE.trim()
}

/// The catalog, less the resources named in `hidden` — those of surfaces
/// switched off.
pub fn resource_catalog(hidden: &[&str]) -> String {
    format!(
        "Available Cydonia resources:\n{}",
        resources::catalog(hidden)
    )
}

/// Instructions for callers with or without a bound project.
pub fn tool_context(bound: bool, hidden: &[&str]) -> String {
    let project = if bound {
        "Project tools work in the project bound to this connection unless a call names \
another one. A named project must be one cydonia has open; the project argument takes its \
directory path."
    } else {
        "Project tools take the project's directory path. Resources are independent of projects."
    };
    format!(
        "{}\n\n{project}\n\n{}\n\n{}",
        workspace(),
        ARTIFACTS.trim(),
        resource_catalog(hidden)
    )
}

/// What a session is told of the team its agent is in: the team's name, its
/// description where it has one, and the handles of its other agents.
pub fn team(name: &str, description: &str, teammates: &[&str]) -> String {
    let mut context = format!("Your team: {name}\n");
    let description = description.trim();
    if !description.is_empty() {
        context.push_str(description);
        context.push('\n');
    }
    if !teammates.is_empty() {
        let handles: Vec<String> = teammates
            .iter()
            .map(|handle| format!("@{handle}"))
            .collect();
        context.push_str(&format!(
            "Your teammates: {}. Message one with session_send.\n",
            handles.join(", ")
        ));
    }
    context
}

/// Current session state alongside static instructions, refreshed each turn.
///
/// `session` is what the session is called by, `@claude#3` or `#43`; without
/// one the context names no session. `article` is the entry number of the article the session was opened
/// under.
pub fn session_context(
    cwd: &Path,
    session: Option<&str>,
    article: Option<u64>,
    mcp_available: bool,
    hidden: &[&str],
) -> String {
    let mut context = format!(
        "Cydonia session context\n{}\n\nCurrent project: {}\n",
        workspace(),
        cwd.display(),
    );
    if let Some(session) = session {
        context.push_str(&format!("Current session: {session}\n"));
    }
    if let Some(article) = article {
        context.push_str(&format!(
            "Current article: #{article}. This session was opened under it. Answer a question about one of its passages here, and file the answer as a note on that passage with article_comment, its first line the question. A follow-up on a note names the note's id: answer it here, and add the answer to that note with article_comment_reply.\n"
        ));
    }
    context.push('\n');
    if mcp_available {
        context.push_str(ARTIFACTS.trim());
        context.push_str("\n\n");
        context.push_str(&resource_catalog(hidden));
    } else {
        context.push_str("Cydonia's MCP connection is unavailable. Required reference documents cannot be loaded. Report this limitation before tasks that depend on Cydonia tools or reference documents; do not guess their behavior.");
    }
    context
}
