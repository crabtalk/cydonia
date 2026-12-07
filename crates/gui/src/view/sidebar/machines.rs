//! The sidebar's machines: a row per saved machine with its status, and the
//! menu that connects to it, disconnects from it or forgets it.

use crate::{
    model::machines::{self, Machine},
    view::{
        kit::{
            menu::{self, Act, MenuHost},
            orb, status,
        },
        sidebar::{Row, Sidebar, SidebarMenu, key_of, row, row_label},
        window::{reach::InWindow as _, root::Cydonia},
    },
};
use bezel::{
    agent::orbs::engine::Frame,
    gpui::{
        self, AnyElement, App, Context, Empty, MouseButton, SharedString, Window, div, prelude::*,
        px,
    },
    theme::{Selection, Theme},
    ui::{
        context_menu::Place as MenuPlace,
        icons,
        menu::Item,
        tooltip::{Tooltip, TooltipExt as _},
    },
};
use cupola::client::{host::HostId, session::Status};
use std::{cell::RefCell, rc::Rc, time::Instant};

impl Sidebar {
    /// One machine: its status's mark, named in its tooltip, and its name. A
    /// press, or the `···` at its end, opens its menu.
    pub(super) fn machine_row(
        &self,
        entry: &Row,
        id: HostId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(machine) = machines::of(cx).and_then(|machines| {
            machines
                .read(cx)
                .listed()
                .into_iter()
                .find(|machine| machine.id == id)
        }) else {
            return Empty.into_any_element();
        };
        let theme = Theme::of(cx).clone();
        let at = SidebarMenu::Machine(id);
        let tint = match machine.status {
            Status::Connected => theme.text,
            _ => theme.text_muted,
        };
        let status = machine.label();
        let failure = machine.failure.clone();
        let place = machine.place.clone();
        let mark = match machine.status {
            Status::Connecting | Status::Reconnecting => {
                let (since, frame) = window
                    .use_keyed_state(
                        SharedString::from(format!("machine-orb-{id}")),
                        cx,
                        |_, _| (Instant::now(), Rc::<RefCell<Frame>>::default()),
                    )
                    .read(cx)
                    .clone();
                status::Mark::Orb(orb::Working {
                    state: orb::of_text(&machine.name),
                    since: since.elapsed(),
                    frame,
                })
            }
            Status::Connected => status::Mark::Settled,
            Status::Disconnected => status::Mark::Stopped,
        };
        let rows: super::MenuRows = Rc::new(move |this, cx| this.machine_rows(id, cx));
        let button = self
            .menu_button(
                SharedString::from(format!("machine-menu-{id}")),
                Some("machine-row"),
                icons::layout::Ellipsis,
                at.clone(),
                MenuPlace::BelowEnd,
                rows.clone(),
                cx,
            )
            .children(self.menu_here(&at, format!("machine-menu-card-{id}"), window, cx));
        let head = row(
            SharedString::from(key_of(entry)),
            "machine-row",
            Selection::new(false, self.emphasized),
            false,
            0,
            self.trail(cx),
            &theme,
        )
        .child(
            div()
                .id(SharedString::from(format!("machine-status-{id}")))
                .flex_none()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(mark.draw(cx))
                .with_tooltip(move |window, cx| {
                    let said = match &failure {
                        Some(failure) => format!("{status} · {place}: {failure}"),
                        None => format!("{status} · {place}"),
                    };
                    Tooltip::text(said, window, cx)
                }),
        )
        .child(row_label(machine.name, tint))
        .child(button);
        self.menu_trigger(head, at.clone(), cx)
            .on_click(cx.listener({
                let rows = rows.clone();
                let at = at.clone();
                move |this, _, window, cx| {
                    let rows = rows.clone();
                    this.toggle_menu(
                        at.clone(),
                        MenuPlace::Below,
                        move |this, _, cx| Self::through(rows(this, cx)),
                        window,
                        cx,
                    );
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &gpui::MouseDownEvent, window, cx| {
                    let rows = rows.clone();
                    this.toggle_menu(
                        at.clone(),
                        MenuPlace::At(press.position),
                        move |this, _, cx| Self::through(rows(this, cx)),
                        window,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }

    /// What a machine's menu does: connect to it or disconnect from it, then
    /// forget it.
    fn machine_rows(&self, id: HostId, cx: &App) -> Vec<(Item, Act)> {
        let Some(machines) = machines::of(cx) else {
            return Vec::new();
        };
        let gone = machines
            .read(cx)
            .listed()
            .iter()
            .find(|machine: &&Machine| machine.id == id)
            .is_none_or(|machine| machine.status == Status::Disconnected);
        let (toggled, removed) = (machines.clone(), machines);
        let toggle = match gone {
            true => menu::row::<Cydonia>(
                Item::action("Connect").with_icon(icons::development::Plug),
                move |root, window, cx| {
                    let connected = toggled.update(cx, |machines, cx| machines.connect(id, cx));
                    if let Err(error) = connected {
                        root.show_error("Cannot connect".into(), format!("{error:#}"), window, cx);
                    }
                },
            ),
            false => menu::row::<Cydonia>(
                Item::action("Disconnect").with_icon(icons::development::Unplug),
                move |_, _, cx| toggled.update(cx, |machines, cx| machines.disconnect(id, cx)),
            ),
        };
        vec![
            toggle,
            menu::row::<Cydonia>(
                Item::action("Remove").with_icon(icons::files::Trash),
                move |root, window, cx| {
                    let removed = removed.update(cx, |machines, cx| machines.remove(id, cx));
                    if let Err(error) = removed {
                        root.show_error(
                            "Cannot remove machine".into(),
                            format!("{error:#}"),
                            window,
                            cx,
                        );
                    }
                },
            ),
        ]
    }
}
