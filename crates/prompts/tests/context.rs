use cydonia_prompts::{self as prompts, resources};
use std::path::Path;

#[test]
fn all_delivery_modes_include_the_shared_workspace_instructions() {
    for available in [false, true] {
        let session = prompts::session_context(
            Path::new("/projects/my project"),
            None,
            None,
            available,
            &[],
        );
        assert!(session.contains(prompts::workspace()));
        assert!(session.contains("/projects/my project"));
        for bound in [false, true] {
            assert!(prompts::tool_context(bound, &[]).contains(prompts::workspace()));
        }
    }
}

#[test]
fn catalog_delivery_never_embeds_full_resource_content() {
    let session = prompts::session_context(Path::new("/project"), None, None, true, &[]);
    let tools = prompts::tool_context(true, &[]);
    assert!(session.contains(&prompts::resource_catalog(&[])));
    assert!(tools.contains(&prompts::resource_catalog(&[])));
    for context in [&session, &tools] {
        assert!(context.contains("Message a saved Cydonia agent"));
        assert!(context.contains("set `agent` to that agent identity's ID"));
    }
    let unavailable = prompts::session_context(Path::new("/project"), None, None, false, &[]);
    for skill in resources::list() {
        assert!(!session.contains(skill.content));
        assert!(!tools.contains(skill.content));
        assert!(!unavailable.contains(skill.content));
    }
    assert!(!unavailable.contains(&prompts::resource_catalog(&[])));
    assert!(unavailable.contains("MCP connection is unavailable"));
}

#[test]
fn tool_context_distinguishes_project_binding() {
    let bound = prompts::tool_context(true, &[]);
    assert!(bound.contains("project bound to this connection"));
    // A bound caller is told it can still name another project, which is the
    // half of the binding a session would otherwise never try.
    assert!(bound.contains("unless a call names"));
    assert!(prompts::tool_context(false, &[]).contains("project's directory path"));
}

/// Every caller that can reach the board tools is told to tag what it is
/// working on — and, the two halves that are easy to leave out, to clear the
/// tag when it answers and to tag again when the same card comes back. A
/// status nobody clears is worse than none at all, and a rule that only fires
/// the first time a card is named fires almost never.
#[test]
fn callers_with_tools_are_told_to_tag_and_untag_cards() {
    for context in [
        prompts::session_context(Path::new("/project"), None, None, true, &[]),
        prompts::tool_context(true, &[]),
        prompts::tool_context(false, &[]),
    ] {
        assert!(context.contains("board_set_card_busy"), "{context}");
        assert!(
            context.contains("A request that names a card is a card you are working"),
            "{context}",
        );
        assert!(context.contains("with false when you answer"), "{context}");
        assert!(
            context.contains("however often one card comes back"),
            "{context}"
        );
    }
    // Nothing is said to a caller with no tools to say it about.
    let unavailable = prompts::session_context(Path::new("/project"), None, None, false, &[]);
    assert!(!unavailable.contains("board_set_card_busy"));
}

#[test]
fn hidden_resources_leave_the_catalog() {
    let catalog = prompts::resource_catalog(&["browser"]);
    assert!(!catalog.contains("skill://browser/SKILL.md"));
    assert!(catalog.contains("skill://markdown/SKILL.md"));
    assert!(prompts::resource_catalog(&[]).contains("skill://browser/SKILL.md"));
}

#[test]
fn a_numbered_session_is_named_in_its_context() {
    let named = prompts::session_context(Path::new("/project"), Some("@claude#3"), None, true, &[]);
    assert!(named.contains("Current session: @claude#3"));
    let unnamed = prompts::session_context(Path::new("/project"), None, None, true, &[]);
    assert!(!unnamed.contains("Current session"));
}

#[test]
fn an_article_session_names_its_article() {
    let under = prompts::session_context(Path::new("/project"), Some("#43"), Some(279), true, &[]);
    assert!(under.contains("Current article: #279"));
    assert!(under.contains("article_comment"));
    assert!(under.contains("article_comment_reply"));
    let loose = prompts::session_context(Path::new("/project"), Some("#43"), None, true, &[]);
    assert!(!loose.contains("Current article"));
}

#[test]
fn a_team_names_its_description_and_the_other_agents() {
    let team = prompts::team(
        "Reviewers",
        "Review every PR before merge.",
        &["lou", "nico"],
    );
    assert!(team.contains("Reviewers"));
    assert!(team.contains("Review every PR before merge."));
    assert!(team.contains("@lou") && team.contains("@nico"));
    assert!(team.contains("session_send"));
    let alone = prompts::team("Reviewers", "", &[]);
    assert!(!alone.contains("teammates"));
}
