//! Opening an app, and loading one from a folder. [`page`] is what its tab
//! draws.

use crate::{
    model::workspace::{Member, Opening},
    view::window::root::{Cydonia, LoadApp},
};
use bezel::gpui::{Context, PathPromptOptions, PromptLevel, Window};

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

    /// Load the app in a folder the person picks, and open it.
    pub(crate) fn load_app_action(
        &mut self,
        _: &LoadApp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        self.close_menu(cx);
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Load".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let Ok(loaded) = this.update(cx, |this, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.load_app(dir, cx))
            }) else {
                return;
            };
            let loaded = loaded.await;
            let refused = this.update_in(cx, |this, window, cx| match loaded {
                Ok(id) => {
                    this.open_app(&id, Opening::Kept, window, cx);
                    None
                }
                Err(why) => Some(window.prompt(
                    PromptLevel::Critical,
                    "The app could not be loaded",
                    Some(&why),
                    &["OK"],
                    cx,
                )),
            });
            if let Ok(Some(answer)) = refused {
                let _ = answer.await;
            }
        })
        .detach();
    }
}
