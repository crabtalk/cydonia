//! An article column's cells: the article a cell names as a chip, which opens
//! it in the pane's drawer, and the picker that changes it.

use crate::{
    model::{table::Table, workspace::references::Resolved},
    view::{
        kit::{
            entry_picker::{EntryPicker, EntryPickerEvent},
            icon::kind_icon,
        },
        table::{Cell, TableView},
        window::reach::InWindow as _,
    },
};
use artifact::{
    kind::Kind,
    reference,
    table::{ColType, rows::Revision},
};
use bezel::{
    gpui::{
        AnyElement, App, AppContext as _, Context, Entity, Focusable as _, MouseButton,
        SharedString, Subscription, Window, div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{icons, popover},
};
use protocol::table::Write;

/// The article picker, open under one cell.
pub(super) struct Picking {
    rowid: i64,
    column: String,
    revision: Revision,
    picker: Entity<EntryPicker>,
    _events: Subscription,
}

impl TableView {
    /// The article `text` names in the table's project, where it names one.
    pub(super) fn article(&self, text: &str, cx: &App) -> Option<Resolved> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        self.workspace
            .read(cx)
            .resolve_from(text, Some(self.table.project), cx)
            .ok()
            .filter(|resolved| resolved.kind == Kind::Article)
    }

    /// Open the article picker under the cell at `rowid` in `column`, on the
    /// article it names.
    pub(super) fn pick_article(
        &mut self,
        rowid: i64,
        column: &str,
        held: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(revision) = self.page(cx).map(|page| page.revision) else {
            return;
        };
        let (workspace, project) = (self.workspace.clone(), self.table.project);
        let picker = cx.new(|cx| {
            EntryPicker::new(workspace, project, held, cx).only(
                Kind::Article,
                "Search articles…",
                cx,
            )
        });
        let events = cx.subscribe_in(
            &picker,
            window,
            |this, picker, event: &EntryPickerEvent, window, cx| {
                if let EntryPickerEvent::Picked(link) = event
                    && let Err(error) = this.link_article(link, cx)
                {
                    picker.update(cx, |picker, cx| picker.refuse(error, cx));
                    return;
                }
                popover::close_popup(this, cx, |this: &mut Self| &mut this.picking);
                window.focus(&this.grid.focus, cx);
            },
        );
        window.focus(&picker.focus_handle(cx), cx);
        self.picking.open(Picking {
            rowid,
            column: column.to_owned(),
            revision,
            picker,
            _events: events,
        });
        cx.notify();
    }

    /// Write the article `link` names into the cell the picker is open on: as
    /// `#12` where it is in the table's project, else as its link.
    fn link_article(&mut self, link: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(open) = self.picking.get() else {
            return Ok(());
        };
        let resolved = self
            .article(link, cx)
            .ok_or_else(|| "Only an article can be linked here.".to_owned())?;
        let written = {
            let workspace = self.workspace.read(cx);
            let home = workspace
                .project(self.table.project)
                .map(|project| project.path.clone());
            let named = workspace
                .link_of(resolved.project, &resolved.showing, cx)
                .unwrap_or_else(|| link.to_owned());
            match reference::parse(&named) {
                Some(reference) => {
                    let own = home
                        .as_deref()
                        .zip(reference.project)
                        .is_some_and(|(home, project)| reference::names(home, project));
                    reference.relative(own).to_string()
                }
                None => named,
            }
        };
        let write = Write::Cells {
            edits: vec![Table::cell_edit(open.rowid, open.column.clone(), written)],
            revision: Some(open.revision),
        };
        self.write(write, cx);
        Ok(())
    }

    /// The picker, anchored under the cell at `rowid` in `column`, while it is
    /// open there.
    pub(super) fn article_picker(&self, rowid: i64, column: &str) -> Option<AnyElement> {
        let open = self.picking.get()?;
        (open.rowid == rowid && open.column == column).then(|| {
            popover::anchored_menu_below(
                "table-article-picker",
                open.picker.clone().into_any_element(),
                self.picking.closing_since(),
            )
        })
    }

    /// The article `text` names as a chip: its mark, its title and its number.
    /// A press opens it in the pane's drawer. Text naming no article is drawn
    /// as written.
    pub(super) fn article_chip(
        &self,
        rowid: i64,
        column: &str,
        text: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let Some(resolved) = self.article(&text, cx) else {
            return div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_color(theme.text_muted)
                .child(text)
                .into_any_element();
        };
        let link = self
            .workspace
            .read(cx)
            .link_of(resolved.project, &resolved.showing, cx);
        div()
            .id(SharedString::from(format!("article-{rowid}-{column}")))
            .min_w_0()
            .flex_shrink_1()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(5.))
            .rounded(px(Theme::inset_radius(Theme::control_radius(), 2.)))
            .bg(theme.element_hover)
            .hover(|chip| chip.bg(theme.accent.opacity(0.14)).text_color(theme.accent))
            .cursor_pointer()
            .child(
                icons::icon(kind_icon(Kind::Article))
                    .size(px(12.))
                    .flex_none()
                    .text_color(theme.text_muted),
            )
            .child(div().min_w_0().truncate().child(resolved.title.clone()))
            .child(
                div()
                    .flex_none()
                    .text_style(TextStyle::Subheadline)
                    .text_color(theme.text_faint)
                    .child(resolved.number.to_string()),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let Some(link) = link.clone() else {
                    return;
                };
                let view = cx.entity();
                this.defer_window(window, cx, move |root, window, cx| {
                    let on = root
                        .leaves
                        .iter()
                        .find(|pane| pane.read(cx).tables.contains(&view))
                        .map(|pane| pane.read(cx).entry.clone());
                    root.peek(on.as_ref(), &link, window, cx);
                });
            }))
            .into_any_element()
    }

    /// Whether `at` is a cell of an article column.
    pub(super) fn is_article(&self, at: &Cell, cx: &App) -> bool {
        let Cell::Value { column, .. } = at else {
            return false;
        };
        self.source
            .read(cx)
            .record
            .columns
            .iter()
            .any(|held| held.name == *column && held.kind == ColType::Article)
    }
}
