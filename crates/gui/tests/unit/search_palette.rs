//! Palette commands and applied workspace search.

use crate::{
    model::project::Machine,
    view::{
        modals::palette::{ApplySearch, Back, Filter, Palette, Pick, ToggleSearch},
        window::{menubar, root::Cydonia},
    },
};
use artifact::kind::Kind;
use bezel::{
    gpui::{self, App, prelude::*},
    theme::Theme,
};

#[test]
fn a_query_reads_as_a_chord_however_it_is_written() {
    let bound = menubar::chord_keys(
        &gpui::Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        },
        "f",
    );
    for query in ["ctrl+shift+f", "Shift Ctrl F", "control-shift-f", "⌃⇧F"] {
        assert_eq!(menubar::query_keys(query), Some(bound.clone()), "{query}");
    }
}

#[test]
fn a_word_or_a_bare_modifier_is_not_a_chord() {
    assert_eq!(menubar::query_keys("find"), None);
    assert_eq!(menubar::query_keys("ctrl"), None);
    assert_eq!(menubar::query_keys("ctrl shift"), None);
}

#[gpui::test]
fn applying_search_hands_the_draft_to_the_workspace(cx: &mut gpui::TestAppContext) {
    use crate::model::{settings::Settings, state::State};
    use bezel::theme::Appearance;
    cx.update(|cx| Theme::install(Appearance::Dark, cx));
    let window =
        cx.add_window(|window, cx| Cydonia::new(Settings::default(), State::default(), window, cx));
    let root = window.root(cx).unwrap();
    let palette = window
        .update(cx, |this, window, cx| {
            let workspace = this.workspace.clone();
            let root = cx.entity().downgrade();
            cx.new(|cx| Palette::new(workspace, root, Vec::new(), window, cx))
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        palette.update(cx, |palette, cx| {
            palette
                .field
                .update(cx, |field, cx| field.set_content("retry", cx));
            palette.filter = Some(Filter::Kind(Kind::Article));
            palette.apply(&ApplySearch, window, cx);
        });
    })
    .unwrap();
    root.read_with(cx, |this, cx| {
        assert_eq!(this.search.read(cx).query().unwrap().text(), "retry");
        assert_eq!(
            this.search.read(cx).draft(),
            ("retry".to_owned(), Some(Kind::Article))
        );
    });
}

#[gpui::test]
fn a_submenu_opens_a_page_of_its_commands_and_escape_goes_back(cx: &mut gpui::TestAppContext) {
    use crate::model::{settings::Settings, state::State};
    use bezel::theme::Appearance;
    cx.update(|cx| Theme::install(Appearance::Dark, cx));
    let command = |name: &str, menu: &str| menubar::Command {
        name: name.to_owned().into(),
        menu: menu.to_owned().into(),
        run: menubar::Run::Action(Box::new(ToggleSearch)),
        shortcut: None,
        keys: None,
    };
    let page = menubar::Command {
        run: menubar::Run::Page(vec![
            command("Alice", "File › Agents"),
            command("Bob", "File › Agents"),
        ]),
        ..command("Agents", "File")
    };
    let window =
        cx.add_window(|window, cx| Cydonia::new(Settings::default(), State::default(), window, cx));
    window
        .update(cx, |this, window, cx| {
            let workspace = this.workspace.clone();
            let root = cx.entity().downgrade();
            let palette = cx.new(|cx| Palette::new(workspace, root, Vec::new(), window, cx));
            palette.update(cx, |palette, cx| {
                palette.commands = vec![command("Close", "File"), page];
                let names = |palette: &Palette, cx: &App| -> Vec<String> {
                    palette
                        .shown(cx)
                        .iter()
                        .filter_map(|pick| match pick {
                            Pick::Command(command) => Some(command.name.to_string()),
                            Pick::Hit(_) => None,
                        })
                        .collect()
                };
                palette.open_page_named("File", "Agents", cx);
                assert_eq!(names(palette, cx), ["Alice", "Bob"]);
                palette
                    .field
                    .update(cx, |field, cx| field.set_content("bo", cx));
                palette.refresh(cx);
                assert_eq!(names(palette, cx), ["Bob"]);
            });
            palette.update(cx, |palette, cx| palette.back(&Back, window, cx));
            palette.update(cx, |palette, cx| {
                assert!(palette.pages.is_empty());
                palette
                    .field
                    .update(cx, |field, cx| field.set_content(">", cx));
                palette.refresh(cx);
                assert_eq!(
                    palette
                        .shown(cx)
                        .iter()
                        .filter_map(|pick| match pick {
                            Pick::Command(command) => Some(command.name.to_string()),
                            Pick::Hit(_) => None,
                        })
                        .collect::<Vec<_>>(),
                    ["Close", "Agents"]
                );
            });
        })
        .unwrap();
}

#[gpui::test]
fn commands_run_last_lead_and_a_prefix_lists_commands_alone(cx: &mut gpui::TestAppContext) {
    use crate::model::{settings::Settings, state::State};
    use bezel::theme::Appearance;
    cx.update(|cx| Theme::install(Appearance::Dark, cx));
    let command = |name: &str| menubar::Command {
        name: name.to_owned().into(),
        menu: "File".into(),
        run: menubar::Run::Action(Box::new(ToggleSearch)),
        shortcut: None,
        keys: None,
    };
    let state = State {
        commands: vec!["File › Close".into(), "File › Gone".into()],
        ..State::default()
    };
    let window = cx.add_window(|window, cx| Cydonia::new(Settings::default(), state, window, cx));
    window
        .update(cx, |this, window, cx| {
            let workspace = this.workspace.clone();
            let root = cx.entity().downgrade();
            let palette = cx.new(|cx| Palette::new(workspace, root, Vec::new(), window, cx));
            palette.update(cx, |palette, cx| {
                palette.commands = vec![command("Open"), command("Close"), command("Save")];
                let names = |palette: &Palette, cx: &App| -> Vec<String> {
                    palette
                        .shown(cx)
                        .iter()
                        .filter_map(|pick| match pick {
                            Pick::Command(command) => Some(command.name.to_string()),
                            Pick::Hit(_) => None,
                        })
                        .collect()
                };
                palette.match_commands(cx);
                assert_eq!(names(palette, cx), ["Close"]);
                palette
                    .field
                    .update(cx, |field, cx| field.set_content(">", cx));
                palette.match_commands(cx);
                assert!(palette.query(cx).is_none());
                assert_eq!(names(palette, cx), ["Close", "Open", "Save"]);
                assert!(
                    palette
                        .shown(cx)
                        .iter()
                        .all(|pick| matches!(pick, Pick::Command(_)))
                );
                palette
                    .field
                    .update(cx, |field, cx| field.set_content("> sa", cx));
                palette.match_commands(cx);
                assert_eq!(names(palette, cx), ["Save"]);
            });
        })
        .unwrap();
}

#[gpui::test]
fn slash_entry_kinds_follow_features_and_keep_their_picker_filter(cx: &mut gpui::TestAppContext) {
    use crate::{
        model::{settings::Settings, state::State},
        view::kit::{
            link,
            new::{self, New},
        },
    };
    use bezel::theme::Appearance;
    use editor::SlashItem;
    use std::rc::Rc;

    cx.update(|cx| Theme::install(Appearance::Dark, cx));
    let window =
        cx.add_window(|window, cx| Cydonia::new(Settings::default(), State::default(), window, cx));
    window
        .update(cx, |root, window, cx| {
            for enabled in [false, true] {
                root.workspace.update(cx, |workspace, _| {
                    workspace.settings.features.canvases = enabled;
                    workspace.settings.features.designs = enabled;
                    workspace.settings.features.tables = enabled;
                });
                let labels: Vec<_> = link::slash_items(root.workspace.read(cx))
                    .into_iter()
                    .filter_map(|item| match item {
                        SlashItem::Row(row) => Some(row.label.to_string()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(labels.iter().any(|label| label == "Canvas"), enabled);
                assert_eq!(labels.iter().any(|label| label == "Design"), enabled);
                assert_eq!(
                    new::offered(root.workspace.read(cx), Machine::Local, None, cx)
                        .kinds
                        .iter()
                        .any(|kind| matches!(kind, New::Design)),
                    enabled,
                );
                assert_eq!(labels.iter().any(|label| label == "Table entry"), enabled);
            }
            let root_entity = cx.entity().downgrade();
            let palette = cx.new(|cx| {
                Palette::new(
                    root.workspace.clone(),
                    root_entity.clone(),
                    Vec::new(),
                    window,
                    cx,
                )
            });
            for kind in [Kind::Session, Kind::Canvas, Kind::Design, Kind::Table] {
                palette.update(cx, |palette, cx| {
                    palette.linking = Some(Rc::new(|_, _, _, _| {}));
                    palette.filter = Some(Filter::Kind(kind));
                    assert_eq!(palette.filters(cx).len(), 1);
                    assert_eq!(palette.filters(cx)[0].0, Some(Filter::Kind(kind)));
                    palette.step_filter(1, cx);
                    assert_eq!(palette.kind(cx), Some(kind));
                });
            }
        })
        .unwrap();
}
