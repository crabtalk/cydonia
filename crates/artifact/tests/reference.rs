//! The written form of a reference.

use cydonia_artifact::reference::{
    Partial, Prefix, Reference, Span, Target, Within, parse, partial,
};

fn entry(project: Option<&str>, number: u64, turns: Option<(u64, u64)>) -> Option<Reference<'_>> {
    Some(Reference {
        project,
        target: Target::Entry {
            number,
            within: turns.map(|(from, to)| Within::Span(Span { from, to })),
        },
    })
}

fn heading<'a>(project: Option<&'a str>, number: u64, anchor: &'a str) -> Option<Reference<'a>> {
    Some(Reference {
        project,
        target: Target::Entry {
            number,
            within: Some(Within::Heading(anchor)),
        },
    })
}

fn card<'a>(project: Option<&'a str>, key: &'a str, handle: u64) -> Option<Reference<'a>> {
    Some(Reference {
        project,
        target: Target::Card { key, handle },
    })
}

fn agent<'a>(project: Option<&'a str>, handle: &'a str) -> Option<Reference<'a>> {
    Some(Reference {
        project,
        target: Target::Agent {
            handle,
            session: None,
        },
    })
}

#[test]
fn every_form_in_the_spec_parses() {
    assert_eq!(parse("#43"), entry(None, 43, None));
    assert_eq!(parse("#43:5"), entry(None, 43, Some((5, 5))));
    assert_eq!(parse("#43:5-7"), entry(None, 43, Some((5, 7))));
    assert_eq!(parse("DEV-12"), card(None, "DEV", 12));
    assert_eq!(parse("foo#43"), entry(Some("foo"), 43, None));
    assert_eq!(parse("foo#43:5-7"), entry(Some("foo"), 43, Some((5, 7))));
    assert_eq!(parse("foo#DEV-12"), card(Some("foo"), "DEV", 12));
    assert_eq!(
        parse("cydonia://foo#43:5-7"),
        entry(Some("foo"), 43, Some((5, 7)))
    );
    assert_eq!(parse("cydonia://#43"), entry(None, 43, None));
    assert_eq!(parse("cydonia://resources/board"), None);
    assert_eq!(parse("#12#setup"), heading(None, 12, "setup"));
    assert_eq!(
        parse("foo#12#set-up_2"),
        heading(Some("foo"), 12, "set-up_2")
    );
    assert_eq!(
        parse("cydonia://foo#12#café"),
        heading(Some("foo"), 12, "café")
    );
    let sheet = |project, number, id, range: Option<&str>| {
        Some(Reference::entry(
            project,
            number,
            Some(Within::Sheet {
                id,
                range: range.map(|range| range.parse().unwrap()),
            }),
        ))
    };
    assert_eq!(parse("#9/2"), sheet(None, 9, Some(2), None));
    assert_eq!(
        parse("cydonia://foo#9/2"),
        sheet(Some("foo"), 9, Some(2), None)
    );
    assert_eq!(parse("#9/0"), None);
    assert_eq!(parse("#9!B2:D10"), sheet(None, 9, None, Some("B2:D10")));
    assert_eq!(
        parse("foo#9/2!C:C"),
        sheet(Some("foo"), 9, Some(2), Some("C:C"))
    );
    assert_eq!(parse("#9!B0"), None);
    assert_eq!(parse("@claude"), agent(None, "claude"));
    assert_eq!(parse("foo@claude-2"), agent(Some("foo"), "claude-2"));
    assert_eq!(parse("cydonia://foo@claude"), agent(Some("foo"), "claude"));
    assert_eq!(
        parse("alice/foo/@claude"),
        agent(Some("alice/foo"), "claude")
    );
    let session = |project, n, turns| {
        Some(Reference {
            project,
            target: Target::Agent {
                handle: "claude",
                session: Some((n, turns)),
            },
        })
    };
    assert_eq!(parse("@claude#3"), session(None, 3, None));
    assert_eq!(
        parse("cydonia://foo@claude#3:5-7"),
        session(Some("foo"), 3, Some(Span { from: 5, to: 7 }))
    );
}

#[test]
fn every_form_writes_back_as_it_parses() {
    for written in [
        "#43",
        "#43:5",
        "#43:5-7",
        "DEV-12",
        "foo#43",
        "foo#43:5-7",
        "foo#DEV-12",
        "#12#setup",
        "foo#12#set-up_2",
        "#9/2",
        "foo#9/2",
        "#9!B2:D10",
        "foo#9/2!C:C",
        "#9/2!3:5",
        "@claude",
        "foo@claude",
        "@claude#3",
        "foo@claude#3:5-7",
    ] {
        assert_eq!(parse(written).unwrap().to_string(), written);
    }
    assert_eq!(parse("foo#43:5-7").unwrap().link(), "cydonia://foo#43:5-7");
}

#[test]
fn numeric_titles_are_not_references() {
    assert_eq!(parse("12"), None);
    assert_eq!(parse("#0"), None);
    assert_eq!(parse("#-1"), None);
    assert_eq!(parse("#+5"), None);
}

/// A key may end in a digit, so a handle splits at its last dash.
#[test]
fn a_handle_splits_at_its_last_dash() {
    assert_eq!(parse("ROA2-5"), card(None, "ROA2", 5));
    assert_eq!(parse("my-app#ROA2-5"), card(Some("my-app"), "ROA2", 5));
}

#[test]
fn malformed_text_is_not_a_reference() {
    for text in [
        "",
        "#",
        "43",
        "#0",
        "#-1",
        "#43:",
        "#43:0",
        "#43:7-5",
        "#43:5-",
        "#43:-5",
        "#43:5:6",
        "# 43",
        "#43 ",
        "DEV-",
        "-12",
        "DEV-0",
        "DEV 12",
        "#DEV-12:5",
        "my notes#43",
        "a:b#43",
        "a#b#43",
        "hello",
        "#+5",
        "#12#",
        "#12#Set up",
        "#12#a:b",
        "#12#a#b",
        "#12:5#a",
        "#DEV-12#a",
        "@",
        "foo@",
        "@Claude",
        "a b@claude",
        "me@example.com",
        "@claude#",
        "@claude#0",
        "@claude#3:",
        "@claude#3#a",
    ] {
        assert_eq!(parse(text), None, "{text:?}");
    }
}

#[test]
fn a_run_writes_back_as_it_was_read() {
    assert_eq!(Span { from: 5, to: 5 }.to_string(), "5");
    assert_eq!(Span { from: 5, to: 7 }.to_string(), "5-7");
}

fn typed<'a>(project: Option<&'a str>, target: Prefix<'a>) -> Option<Partial<'a>> {
    Some(Partial { project, target })
}

#[test]
fn the_start_of_a_reference_reads_as_far_as_it_is_written() {
    assert_eq!(partial("#"), typed(None, Prefix::Number("")));
    assert_eq!(partial("#4"), typed(None, Prefix::Number("4")));
    assert_eq!(partial("4"), typed(None, Prefix::Number("4")));
    assert_eq!(partial("bezel#"), typed(Some("bezel"), Prefix::Number("")));
    assert_eq!(
        partial("bezel#11"),
        typed(Some("bezel"), Prefix::Number("11"))
    );
    assert_eq!(
        partial("cydonia://bezel#1"),
        typed(Some("bezel"), Prefix::Number("1"))
    );
    assert_eq!(partial("DE"), typed(None, Prefix::Key("DE")));
    assert_eq!(partial("bezel#DE"), typed(Some("bezel"), Prefix::Key("DE")));
}

#[test]
fn a_key_and_a_dash_start_a_card() {
    let card = |key, handle| Prefix::Card { key, handle };
    assert_eq!(partial("DEV-"), typed(None, card("DEV", "")));
    assert_eq!(partial("dev-12"), typed(None, card("dev", "12")));
    assert_eq!(
        partial("bezel#DEV-1"),
        typed(Some("bezel"), card("DEV", "1"))
    );
    assert_eq!(partial("V2-3"), typed(None, card("V2", "3")));
}

#[test]
fn text_no_reference_starts_with_is_none() {
    for text in [
        "#4:",
        "-1",
        "DEV-1a",
        "DEV--1",
        "my notes#4",
        "a:b#4",
        "a#b#4",
        "#4 ",
        "two words",
    ] {
        assert_eq!(partial(text), None, "{text:?}");
    }
}

/// A reference written in the project it names drops the name: `DEV-12` and
/// `#43` at home, `foo#DEV-12` and `foo#43` elsewhere.
#[test]
fn a_reference_at_home_drops_its_project() {
    let card = card(Some("foo"), "DEV", 12).unwrap();
    assert_eq!(card.clone().relative(true).to_string(), "DEV-12");
    assert_eq!(card.relative(false).to_string(), "foo#DEV-12");
    let entry = entry(Some("foo"), 43, None).unwrap();
    assert_eq!(entry.clone().relative(true).to_string(), "#43");
    assert_eq!(entry.relative(false).to_string(), "foo#43");
}

#[test]
fn hosted_references_round_trip() {
    for written in [
        "alice/notes/12",
        "01HF/notes/12:5-7",
        "alice/notes/12#setup",
        "alice/notes/ROAD-12",
    ] {
        let parsed = parse(written).unwrap();
        let (account, project) = parsed.hosted().unwrap();
        assert_eq!(project, "notes");
        assert_eq!(account, written.split('/').next().unwrap());
        assert_eq!(parsed.to_string(), written);
        assert_eq!(parse(&parsed.link()), Some(parsed.clone()));
        assert_eq!(parsed.relative(true).to_string(), written);
    }
    assert_eq!(
        parse("alice/notes/12#setup").unwrap().target,
        Target::Entry {
            number: 12,
            within: Some(Within::Heading("setup"))
        }
    );
    assert_eq!(
        parse("alice/notes/ROAD-12").unwrap().target,
        Target::Card {
            key: "ROAD",
            handle: 12
        }
    );
    for written in [
        "alice//12",
        "/notes/12",
        "alice/notes/",
        "alice/../12",
        "alice/notes/0",
        "alice/notes/#12",
        "alice/notes/sub/12",
        "alice/my notes/12",
    ] {
        assert_eq!(parse(written), None, "{written}");
    }
}
