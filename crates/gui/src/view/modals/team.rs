//! The team modal: a team's icon, name and description, for a new team or one
//! already kept. Nothing is written until Save.

use crate::{
    model::{host::Answered as _, project::Machine, workspace::Workspace},
    view::{
        kit::{
            dialog::Dialog,
            form,
            icon::{self, TeamMark as _},
        },
        sidebar::{Group, Row},
        window::root::Cydonia,
    },
};
use bezel::{
    gpui::{
        App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
        KeyBinding, SharedString, Subscription, WeakEntity, Window, actions, div, prelude::*, px,
    },
    theme::Theme,
    ui::{
        icon_picker::{IconPicker, IconPickerEvent},
        icons,
        input::{Shape, TextField},
        popover::{self, DialogActions, Popup},
        tooltip::{Tooltip, TooltipExt as _},
    },
};
use protocol::team::Team;

/// Claimed on the name field, so `enter` saves.
const TEAM_CONTEXT: &str = "CydoniaTeam";
/// The team's mark inside its preview.
const PREVIEW_GLYPH: f32 = 24.;
/// The rows the description field shows before it scrolls.
const DESCRIPTION_ROWS: (usize, usize) = (3, 6);

actions!(cydonia_team, [SaveTeam]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", SaveTeam, Some(TEAM_CONTEXT))]
}

/// The icon picker, open under the team's icon.
struct Picking {
    picker: Entity<IconPicker>,
    _events: Subscription,
}

/// A team being made or changed, as a modal.
pub(crate) struct TeamModal {
    /// What Save writes, but for the name and description, which are the
    /// fields'.
    draft: Team,
    /// Whether `draft` is kept already.
    kept: bool,
    name: Entity<TextField>,
    description: Entity<TextField>,
    picking: Popup<Picking>,
    /// Why the last Save was refused.
    error: Option<SharedString>,
    /// Whether a Save waits on its answer.
    saving: bool,
    workspace: Entity<Workspace>,
    root: WeakEntity<Cydonia>,
}

impl Cydonia {
    /// Raise the modal on the team `team`, or on a new one where it is `None`.
    pub(crate) fn edit_team(
        &mut self,
        team: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        self.close_menu(cx);
        let workspace = self.workspace.clone();
        let root = cx.entity().downgrade();
        self.toggle_modal(window, cx, |_, cx| {
            TeamModal::new(team.as_deref(), workspace, root, cx)
        });
    }
}

impl TeamModal {
    fn new(
        team: Option<&str>,
        workspace: Entity<Workspace>,
        root: WeakEntity<Cydonia>,
        cx: &mut Context<Self>,
    ) -> Self {
        let model = workspace.read(cx);
        let held = team.and_then(|id| model.team(id)).cloned();
        let kept = held.is_some();
        let draft = held.unwrap_or_else(|| Team::new(""));
        let placeholder = model.roster(Machine::Local).free_team_name();
        let name = form::field(TEAM_CONTEXT, draft.name.clone(), "", cx);
        name.update(cx, |field, cx| field.set_placeholder(placeholder, cx));
        let (min, max) = DESCRIPTION_ROWS;
        let description = cx.new(|cx| {
            TextField::new(cx)
                .with_shape(Shape::Grow { min, max })
                .with_placeholder("what this team is for, as its agents are told it")
        });
        description.update(cx, |field, cx| {
            field.set_content(SharedString::from(draft.description.clone()), cx)
        });
        Self {
            draft,
            kept,
            name,
            description,
            picking: Popup::default(),
            error: None,
            saving: false,
            workspace,
            root,
        }
    }

    /// Open the icon picker under the team's icon, on the glyph it has.
    fn pick_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.draft.icon.clone().map(Into::into);
        let picker = cx.new(|cx| IconPicker::new(icon::TEAM_ICONS, chosen.clone(), cx));
        picker.update(cx, |picker, cx| picker.reset(chosen, window, cx));
        let events = cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &IconPickerEvent, window, cx| {
                if let IconPickerEvent::Picked(icon) = event {
                    this.draft.icon = Some(icon.to_string());
                }
                popover::close_popup(this, cx, |this: &mut Self| &mut this.picking);
                window.focus(&this.name.focus_handle(cx), cx);
            },
        );
        self.picking.open(Picking {
            picker,
            _events: events,
        });
        cx.notify();
    }

    fn save(&mut self, _: &SaveTeam, _: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let mut team = self.draft.clone();
        team.name = self.name.read(cx).content().to_string();
        team.description = self.description.read(cx).content().to_string();
        self.saving = true;
        let kept = self.kept;
        let saved = self.workspace.update(cx, |workspace, cx| match kept {
            true => {
                let id = team.id.clone();
                workspace
                    .update_team(team, cx)
                    .answered(workspace, cx, |_, saved, _| saved.map(|()| id))
            }
            false => workspace.create_team(team, cx),
        });
        saved
            .answered(self, cx, move |this, saved, cx| {
                this.saving = false;
                match saved {
                    Ok(id) => {
                        if !kept {
                            let row = Row::Group(Group::Team(id));
                            let _ = this.root.update(cx, |root, cx| {
                                root.sidebar
                                    .update(cx, |sidebar, cx| sidebar.reveal(&row, cx))
                            });
                        }
                        cx.emit(DismissEvent);
                    }
                    Err(why) => {
                        this.error = Some(why.into());
                        cx.notify();
                    }
                }
            })
            .detach();
    }
}

impl EventEmitter<DismissEvent> for TeamModal {}

impl Focusable for TeamModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for TeamModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let (title, answer) = match self.kept {
            true => (format!("Edit {}", self.draft.name), "Save"),
            false => ("New team".to_owned(), "Create"),
        };
        let picker = self.picking.get().map(|open| {
            popover::anchored_menu_below(
                "team-icon-picker",
                open.picker.clone().into_any_element(),
                self.picking.closing_since(),
            )
        });
        let icon = div()
            .id("team-icon")
            .size(px(form::PREVIEW_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(Theme::control_radius()))
            .bg(theme.element_hover)
            .cursor_pointer()
            .hover(|el| el.bg(theme.element_active))
            .with_tooltip(|window, cx| Tooltip::text("Choose icon", window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.pick_icon(window, cx)))
            .child(
                icons::icon(self.draft.mark())
                    .size(px(PREVIEW_GLYPH))
                    .text_color(theme.text),
            )
            .children(picker);
        let buttons = DialogActions::new("team", answer)
            .cancel(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_confirm(cx.listener(|this, _, window, cx| this.save(&SaveTeam, window, cx)));
        let actions = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(self.error.clone().map(|why| form::error(&theme, why)))
            .child(buttons);
        let dialog = Dialog {
            id: "team-dialog",
            wide: true,
            title: popover::dialog_title(&theme, title).into_any_element(),
            body: vec![
                form::preview(icon).into_any_element(),
                form::labelled(&theme, form::WIDE_LABEL, "Name", self.name.clone()),
                form::labelled(
                    &theme,
                    form::WIDE_LABEL,
                    "Description",
                    self.description.clone(),
                ),
            ],
            actions: actions.into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
            cx,
        );
        div().on_action(cx.listener(Self::save)).child(dialog)
    }
}
