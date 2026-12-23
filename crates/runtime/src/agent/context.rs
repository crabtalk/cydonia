//! App context sent alongside each user prompt, including resumed sessions.

use artifact::session::number::Number;
use cydonia_acp::proto::{
    ContentBlock, EmbeddedResource, EmbeddedResourceResource, TextResourceContents,
};
use std::path::Path;

/// `blocks` with the context after them. `number` is what the session is
/// called by, and `team` what it is told of its agent's team.
pub fn prompt(
    cwd: &Path,
    number: Option<&Number>,
    team: Option<&str>,
    mcp_available: bool,
    embedded_context: bool,
    mut blocks: Vec<ContentBlock>,
) -> Vec<ContentBlock> {
    let session = number.map(ToString::to_string);
    let mut context = mcp::context::session(
        cwd,
        session.as_deref(),
        mcp_available,
        &super::serve::hidden_resources(),
    );
    if let Some(team) = team {
        context.push_str("\n\n");
        context.push_str(team);
    }
    let context = if embedded_context {
        ContentBlock::Resource(EmbeddedResource {
            resource: EmbeddedResourceResource::Text(TextResourceContents {
                uri: "cydonia://session/context".to_owned(),
                text: context,
                mime_type: Some("text/plain".to_owned()),
                meta: None,
            }),
            annotations: None,
            meta: None,
        })
    } else {
        context.into()
    };
    // Agents may derive a temporary title from the first text block.
    blocks.push(context);
    blocks
}
