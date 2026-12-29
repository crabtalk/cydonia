//! Opening an app. [`page`] is what its tab draws.

use crate::{
    model::workspace::{Member, Opening},
    view::window::{
        menubar::{Command, Run},
        root::{Cydonia, OpenApp},
    },
};
use bezel::gpui::{Context, Window};

pub(crate) mod page;

impl Cydonia {
    /// Open the page `id` for the user: in the space holding it, or the pane in
    /// front. Nothing for one an agent alone opens.
    pub(crate) fn open_app(
        &mut self,
        id: &str,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let Some(run) = self
            .workspace
            .read(cx)
            .app_page(id)
            .filter(|(_, page)| page.screen.direct)
            .map(|(_, page)| page.run.clone())
        else {
            return;
        };
        run.update(cx, |run, cx| run.open(cx));
        self.enter_member(Member::app(id), opening, window, cx);
        cx.notify();
    }

    pub(crate) fn open_app_action(
        &mut self,
        action: &OpenApp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_app(&action.page, Opening::Kept, window, cx);
    }

    /// A command for each app page the user may open.
    pub(crate) fn app_commands(&self, cx: &Context<Self>) -> Vec<Command> {
        self.workspace
            .read(cx)
            .served
            .iter()
            .flat_map(|app| app.pages.iter().map(move |page| (app, page)))
            .filter(|(_, page)| page.screen.direct)
            .map(|(app, page)| Command {
                name: format!("Open {}", page.screen.title).into(),
                menu: format!("Apps › {}", app.server).into(),
                run: Run::Action(Box::new(OpenApp {
                    page: page.id.clone(),
                })),
                shortcut: None,
                keys: None,
            })
            .collect()
    }
}
