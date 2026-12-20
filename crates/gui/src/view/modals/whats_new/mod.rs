//! What's New: the latest release's notes over the window, raised on the
//! first launch after they change, and again from the app menu or Settings ›
//! General. The shell is here; what a release shows is `release`.

pub(crate) mod release;

use crate::{
    model::version::Version,
    view::{
        kit::{
            dialog::{Answer, Dialog, answers},
            pager,
        },
        window::root::{Cydonia, WhatsNew},
    },
};
use bezel::{
    gpui::{
        App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Window, div,
        prelude::*,
    },
    theme::Theme,
    ui::popover,
};

/// The notes, over the window.
pub(crate) struct Notes {
    body: Entity<release::Body>,
    focus: FocusHandle,
}

impl Cydonia {
    /// Raise What's New, and record its notes as shown.
    pub(crate) fn whats_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace.update(cx, |workspace, _| {
            workspace.saw_release(Version::new(release::VERSION))
        });
        self.close_menu(cx);
        self.toggle_modal(window, cx, |_, cx| Notes::new(cx));
    }

    pub(crate) fn whats_new_action(
        &mut self,
        _: &WhatsNew,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.whats_new(window, cx);
    }

    /// [`Self::whats_new`], once per version of the notes.
    pub(crate) fn whats_new_once(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let notes = Version::new(release::VERSION);
        if self.workspace.read(cx).release_unseen(&notes) {
            self.whats_new(window, cx);
        }
    }
}

impl Notes {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            body: cx.new(release::Body::new),
            focus: cx.focus_handle(),
        }
    }
}

impl Notes {
    /// Turn to page `page` of the notes.
    fn show(&mut self, page: usize, cx: &mut Context<Self>) {
        self.body.update(cx, |body, cx| {
            body.page = page;
            cx.notify();
        });
        cx.notify();
    }
}

impl EventEmitter<DismissEvent> for Notes {}

impl Focusable for Notes {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Notes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let page = self.body.read(cx).page;
        let pages = release::HEADLINES.len();
        let last = page + 1 >= pages;
        // One dot a page, where there is more than one.
        let dots = (pages > 1).then(|| {
            div().flex().children((0..pages).map(|at| {
                pager::dot(
                    "whats-new-page",
                    at,
                    at == page,
                    format!("Page {}", at + 1),
                    &theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.show(at, cx)))
            }))
        });
        let answer: Answer = match last {
            true => Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            false => Box::new(cx.listener(move |this, _, _, cx| this.show(page + 1, cx))),
        };
        let dialog = Dialog {
            id: "whats-new-dialog",
            wide: true,
            title: popover::dialog_title(&theme, format!("What's new in {}", release::VERSION))
                .into_any_element(),
            body: vec![
                popover::dialog_body(&theme, release::HEADLINES[page]).into_any_element(),
                self.body.clone().into_any_element(),
            ],
            answers: div()
                .flex()
                .flex_row()
                .items_center()
                .children(dots)
                .child(
                    answers(
                        &theme,
                        "whats-new",
                        None,
                        None,
                        if last { "Done" } else { "Next" },
                        Some(answer),
                    )
                    .mt_0()
                    .flex_1(),
                )
                .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        );
        div().track_focus(&self.focus).child(dialog)
    }
}
