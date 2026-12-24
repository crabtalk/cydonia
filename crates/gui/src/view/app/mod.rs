//! Opening an app. [`page`] is what its tab draws.

use crate::{
    model::workspace::{Member, Opening},
    view::window::root::Cydonia,
};
use bezel::gpui::{Context, Window};

pub(crate) mod page;

impl Cydonia {
    /// Open the app `id` for the user: the space holding it, or the pane in front.
    pub(crate) fn open_app(
        &mut self,
        id: &str,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        if let Some(run) = self
            .workspace
            .read(cx)
            .served(id)
            .map(|held| held.run.clone())
        {
            run.update(cx, |run, cx| run.open(cx));
        }
        self.enter_member(Member::app(id), opening, window, cx);
        cx.notify();
    }
}
