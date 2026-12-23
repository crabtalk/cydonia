//! The question a new session of an agent set to choose on creation asks:
//! GUI or Terminal.

use crate::{
    model::project::Machine,
    view::{kit::dialog::Dialog, window::root::Cydonia},
};
use artifact::session::mode::Mode;
use bezel::{
    gpui::{
        App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, WeakEntity, Window, div,
        prelude::*,
    },
    theme::Theme,
    ui::{
        popover::{self, DialogActions},
        widgets::{ButtonStyle, Buttons as _},
    },
};
use protocol::agent::Creation;
use std::rc::Rc;

/// What a pick starts.
type Start = Rc<dyn Fn(&mut Cydonia, Mode, &mut Window, &mut Context<Cydonia>)>;

/// The GUI-or-Terminal question for a new session, as a modal.
pub(crate) struct SessionMode {
    name: String,
    start: Start,
    root: WeakEntity<Cydonia>,
    focus: FocusHandle,
}

impl Cydonia {
    /// Run `start` with the mode a new session as `identity`, which `machine`
    /// keeps, opens in: the
    /// one picked, where the identity chooses on creation, else `None` for
    /// the identity's own.
    pub(crate) fn with_session_mode(
        &mut self,
        machine: Machine,
        identity: &str,
        start: impl Fn(&mut Self, Option<Mode>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self
            .workspace
            .read(cx)
            .identity_on(machine, identity)
            .filter(|agent| agent.creation == Creation::Choose)
        else {
            start(self, None, window, cx);
            return;
        };
        let name = agent.name.clone();
        let root = cx.entity().downgrade();
        let start: Start =
            Rc::new(move |root, mode, window, cx| start(root, Some(mode), window, cx));
        self.close_menu(cx);
        self.toggle_modal(window, cx, |_, cx| SessionMode {
            name,
            start,
            root,
            focus: cx.focus_handle(),
        });
    }
}

impl SessionMode {
    fn pick(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        let (root, start) = (self.root.clone(), self.start.clone());
        window.defer(cx, move |window, cx| {
            root.update(cx, |root, cx| start(root, mode, window, cx))
                .ok();
        });
    }
}

impl EventEmitter<DismissEvent> for SessionMode {}

impl Focusable for SessionMode {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SessionMode {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let terminal = theme
            .button("Terminal", ButtonStyle::Secondary, None)
            .id("session-mode-terminal")
            .on_click(cx.listener(|this, _, window, cx| this.pick(Mode::Terminal, window, cx)));
        let dialog = Dialog {
            id: "session-mode-dialog",
            wide: false,
            title: popover::dialog_title(&theme, format!("New session as {}", self.name))
                .into_any_element(),
            body: vec![
                popover::dialog_body(
                    &theme,
                    "Open it in the GUI, or run the agent in a terminal.",
                )
                .into_any_element(),
            ],
            actions: DialogActions::new("session-mode", "GUI")
                .leading(terminal)
                .cancel(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
                .on_confirm(cx.listener(|this, _, window, cx| this.pick(Mode::Gui, window, cx)))
                .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
            cx,
        );
        div().track_focus(&self.focus).child(dialog)
    }
}
