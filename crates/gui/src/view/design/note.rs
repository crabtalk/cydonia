//! The speaker note under an open slide.

use crate::{
    model::{
        host::Answered as _,
        workspace::{Entry, Workspace},
    },
    view::design::GUTTER,
};
use artifact::design::{Artboard, Design};
use bezel::{
    gpui::{
        Context, Entity, Focusable as _, MouseButton, Render, Task, Window, div, prelude::*, px,
    },
    theme::Theme,
    ui::input::{FieldEvent, Shape, TextField},
};
use std::time::Duration;

const ROWS: usize = 4;
/// How long typing pauses before the note is written.
const PAUSE: Duration = Duration::from_millis(500);

/// One artboard's note, written as typing pauses and when the field goes.
pub(super) struct NoteField {
    pub(super) artboard: String,
    entry: Entry,
    workspace: Entity<Workspace>,
    field: Entity<TextField>,
    /// The note as last read or written.
    saved: String,
    /// The writes not answered yet, until which what the design holds may be
    /// older than [`Self::saved`].
    writing: usize,
    pause: Option<Task<()>>,
}

impl NoteField {
    pub(super) fn new(
        entry: Entry,
        artboard: &Artboard,
        source: Entity<Design>,
        workspace: Entity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved = artboard.note.clone();
        let field = cx.new(|cx| {
            let mut field = TextField::new(cx)
                .with_frame(false)
                .with_shape(Shape::Rows(ROWS))
                .with_label("Speaker notes")
                .with_placeholder("Speaker notes");
            field.set_content(saved.clone(), cx);
            field
        });
        cx.subscribe(&field, |this, _, event: &FieldEvent, cx| {
            if let FieldEvent::Changed(_) = event {
                this.typed(cx);
            }
        })
        .detach();
        cx.observe(&source, |this, source, cx| this.reread(&source, cx))
            .detach();
        cx.on_release(|this, cx| {
            let note = this.field.read(cx).content().to_string();
            if note != this.saved {
                let (entry, artboard) = (this.entry.clone(), this.artboard.clone());
                this.workspace.update(cx, |workspace, cx| {
                    workspace
                        .set_artboard_note(&entry, artboard, note, cx)
                        .detach()
                });
            }
        })
        .detach();
        Self {
            artboard: artboard.id.clone(),
            entry,
            workspace,
            field,
            saved,
            writing: 0,
            pause: None,
        }
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        if self.field.read(cx).content().as_ref() == self.saved {
            self.pause = None;
            return;
        }
        self.pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                this.pause = None;
                this.write(cx);
            });
        }));
    }

    fn write(&mut self, cx: &mut Context<Self>) {
        self.saved = self.field.read(cx).content().to_string();
        self.writing += 1;
        let (entry, artboard, note) = (
            self.entry.clone(),
            self.artboard.clone(),
            self.saved.clone(),
        );
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.set_artboard_note(&entry, artboard, note, cx)
            })
            .answered(self, cx, |this, _, _| this.writing -= 1)
            .detach();
    }

    /// Takes another writer's note, where nothing typed here waits.
    fn reread(&mut self, source: &Entity<Design>, cx: &mut Context<Self>) {
        if self.writing > 0 || self.pause.is_some() {
            return;
        }
        let Some(note) = source
            .read(cx)
            .artboards
            .iter()
            .find(|artboard| artboard.id == self.artboard)
            .map(|artboard| artboard.note.clone())
            .filter(|note| *note != self.saved)
        else {
            return;
        };
        self.saved.clone_from(&note);
        self.field
            .update(cx, |field, cx| field.set_content(note, cx));
    }
}

impl Render for NoteField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .w_full()
            .px(px(GUTTER))
            .py(px(12.))
            .border_t_1()
            .border_color(Theme::of(cx).border)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.field.focus_handle(cx), cx);
                }),
            )
            .child(self.field.clone())
    }
}
