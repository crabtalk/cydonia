//! A card as a link embeds it: a view of its own that observes the card's
//! board and its pictures, so whatever it is embedded in redraws when the
//! card changes or, on another machine, a picture of it lands.

use super::{Docs, Tags, card_preview};
use crate::{
    model::{project::ProjectId, workspace::references},
    view::{
        component::file::pictures::{Assets, Pictures},
        kit::watch::Watch,
        window::root::Cydonia,
    },
};
use artifact::board::Board;
use bezel::{
    gpui::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
        Styled as _, Subscription, WeakEntity, Window, div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
};
use markdown::fence::fence_band;
use std::{path::PathBuf, rc::Rc};

pub(crate) struct CardEmbed {
    board: Entity<Board>,
    /// The project the board is in, where the card's blockers resolve.
    home: ProjectId,
    card: String,
    /// The link it was embedded by, which pressing it opens.
    reference: String,
    /// Where the card's relative picture paths resolve.
    base: Option<PathBuf>,
    docs: Rc<Docs>,
    root: WeakEntity<Cydonia>,
    overflow: Entity<bool>,
    /// The boards holding the cards it waits on.
    watch: Watch,
    /// The pictures beside the card, which the mirror tracks for a card on
    /// another machine.
    _pictures: Option<(Entity<Pictures>, Subscription)>,
    _board: Subscription,
}

impl CardEmbed {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        board: Entity<Board>,
        home: ProjectId,
        card: String,
        reference: String,
        base: Option<PathBuf>,
        docs: Rc<Docs>,
        root: WeakEntity<Cydonia>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pictures = base
            .clone()
            .zip(references::current(cx))
            .map(|(base, workspace)| {
                let assets = artifact::document::assets(&artifact::document::content(&base));
                let pictures = cx
                    .new(|cx| Pictures::new(base, Assets::Dir(assets), workspace.downgrade(), cx));
                let watch = cx.observe(&pictures, |_, _, cx| cx.notify());
                (pictures, watch)
            });
        Self {
            _pictures: pictures,
            _board: cx.observe(&board, |_, _, cx| cx.notify()),
            overflow: cx.new(|_| false),
            watch: Watch::default(),
            board,
            home,
            card,
            reference,
            base,
            docs,
            root,
        }
    }
}

impl Render for CardEmbed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let Some(workspace) = references::current(cx) else {
            return div().into_any_element();
        };
        let blocking: Vec<Entity<Board>> = self
            .board
            .read(cx)
            .card(&self.card)
            .map(|card| {
                workspace
                    .read(cx)
                    .blocking_boards(self.home, card, cx)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.watch.set(&blocking, cx);
        let board = self.board.read(cx);
        let Some(card) = board.card(&self.card) else {
            return div().into_any_element();
        };
        let handle = board.handle_of(card).unwrap_or_default();
        let name = board.name.clone();
        let tags = Tags::of(card, self.home, workspace.read(cx), cx);
        let text = card.text.clone();
        let (doc, shortened) = self.docs.preview(&text);
        let (root, reference) = (self.root.clone(), self.reference.clone());
        div()
            .id(SharedString::from(format!("card-embed-{reference}")))
            .flex()
            .flex_col()
            .cursor_pointer()
            .hover(|el| el.bg(theme.element_hover))
            .child(
                fence_band(&theme)
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .text_style(TextStyle::Caption)
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.text_muted)
                            .child(handle),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .text_style(TextStyle::Caption)
                            .text_color(theme.text_faint)
                            .child(name),
                    )
                    .children(tags.chips(&theme)),
            )
            .child(div().p(px(12.)).child(card_preview(
                &doc,
                self.base.as_deref(),
                None,
                shortened,
                self.overflow.clone(),
                window,
                cx,
            )))
            .on_click(move |_, window, cx| {
                root.update(cx, |root, cx| root.open_reference(&reference, window, cx))
                    .ok();
            })
            .into_any_element()
    }
}
