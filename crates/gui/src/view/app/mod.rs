//! Opening an app. [`page`] is what its tab draws.

use crate::{
    model::{
        host::Answered as _,
        project::Machine,
        session::SessionId,
        workspace::{Member, Opening, Showing},
    },
    view::window::root::{Cydonia, NewSession},
};
use artifact::session::mode::Mode;
use bezel::gpui::{Context, Window};

pub(crate) mod page;

impl Cydonia {
    /// Open the page `id` for the user: in the space holding it, or the pane in
    /// front. One an agent alone opens starts a message to one instead.
    pub(crate) fn open_app(
        &mut self,
        id: &str,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let Some((direct, run)) = self
            .workspace
            .read(cx)
            .app_page(id)
            .map(|(_, page)| (page.screen.direct, page.run.clone()))
        else {
            return;
        };
        if !direct {
            return self.ask_for_app(id, window, cx);
        }
        run.update(cx, |run, cx| run.open(cx));
        self.enter_member(Member::app(id), opening, window, cx);
        cx.notify();
    }

    /// Begin a message that asks an agent to open the page `id`, for the user
    /// to finish and send: in the session in front, else in the latest of the
    /// agent a new session would start as, else in a new one.
    pub(crate) fn ask_for_app(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let Some((app, page)) = workspace.app_page(id) else {
            return;
        };
        let text = format!("Open {} from {} for ", page.screen.title, app.server);
        let takes = |id: &SessionId| {
            workspace
                .session(*id, cx)
                .is_some_and(|chat| chat.mode == Mode::Gui && chat.accepts_input())
        };
        let front = self
            .focused_entry(cx)
            .and_then(|member| match workspace.showing_of(&member, cx) {
                Some((_, Showing::Session(id))) => Some(id),
                _ => None,
            })
            .filter(takes);
        let identity = workspace.session_identity(cx).map(|held| held.id.clone());
        let latest = || {
            workspace
                .current_session(identity.as_deref()?, cx)
                .filter(takes)
        };
        if let Some(session) = front.or_else(latest) {
            self.select_session(session, Opening::Preview, window, cx);
            return self.begin_message(session, text, window, cx);
        }
        let Some(identity) = identity else {
            return self.new_session_action(&NewSession, window, cx);
        };
        self.workspace
            .update(cx, |workspace, cx| {
                let gui = Some(Mode::Gui);
                workspace.new_session_as(Machine::Local, &identity, None, gui, true, cx)
            })
            .answered_in(self, window, cx, |this, session, window, cx| {
                if let Some(session) = session {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.set_draft(session, text, cx));
                    this.land_session(session, window, cx);
                }
            })
            .detach();
    }
}
