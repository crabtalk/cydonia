//! The entry picker a canvas hangs where a reference node goes.

use crate::{
    model::workspace::references,
    view::{
        canvas::CanvasView,
        kit::entry_picker::{EntryPicker, EntryPickerEvent},
    },
};
use bezel::{
    gpui::{AnyElement, App, Context, Entity, Focusable as _, Window, point, prelude::*, px},
    ui::popover,
};

pub(super) struct ReferencePicker {
    picker: Entity<EntryPicker>,
    at: (i64, i64),
}

impl CanvasView {
    pub(crate) fn pick_reference(
        &mut self,
        replace: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.surface.read(cx).editor().options().read_only {
            return;
        }
        let Some(workspace) = references::current(cx) else {
            return;
        };
        let node = replace
            .as_ref()
            .and_then(|id| self.surface.read(cx).editor().canvas().node(id));
        let initial = node
            .and_then(|node| node.url.as_ref().or(node.file.as_ref()))
            .cloned()
            .unwrap_or_default();
        let at = node.map_or(self.at, |node| (node.x + node.width + 8, node.y));
        let project = self.canvas.project;
        let insertion = self.at;
        let picker = cx.new(|cx| EntryPicker::new(workspace, project, initial, cx));
        cx.subscribe_in(
            &picker,
            window,
            move |this, picker, event: &EntryPickerEvent, window, cx| {
                this.at = insertion;
                if let EntryPickerEvent::Picked(url) = event
                    && let Err(error) = this.reference(url, replace.clone(), cx)
                {
                    picker.update(cx, |picker, cx| picker.refuse(error, cx));
                    return;
                }
                popover::close_popup(this, cx, |this| &mut this.reference_picker);
                window.focus(&this.focus_handle(cx), cx);
            },
        )
        .detach();
        window.focus(&picker.focus_handle(cx), cx);
        self.reference_picker.open(ReferencePicker { picker, at });
        cx.notify();
    }

    pub(super) fn reference_picker(&self, cx: &App) -> Option<AnyElement> {
        let opened = self.reference_picker.get()?;
        let surface = self.surface.read(cx);
        let origin = surface.bounds()?.origin;
        let editor = surface.editor();
        let pan = editor.pan();
        let zoom = editor.zoom();
        let position = point(
            origin.x + px(pan.x + opened.at.0 as f32 * zoom),
            origin.y + px(pan.y + opened.at.1 as f32 * zoom),
        );
        Some(popover::menu_at(
            "canvas-entry-picker",
            position,
            opened.picker.clone().into_any_element(),
            self.reference_picker.closing_since(),
        ))
    }
}
