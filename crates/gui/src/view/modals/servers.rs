//! The saved servers, each connected to or disconnected from by its switch,
//! and removed from its menu.

use crate::{
    model::{
        machines::{self, Machine as Server},
        project::Machine,
        workspace::Workspace,
    },
    view::{
        kit::{
            dialog::{self, Dialog},
            form, list,
            menu::{self, MenuHost},
        },
        window::root::Cydonia,
    },
};
use bezel::{
    gpui::{
        self, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
        SharedString, Subscription, WeakEntity, Window, div, prelude::*, px,
    },
    motion::Painter,
    theme::Theme,
    ui::{
        context_menu::{ContextMenu, Place},
        icons, loaders,
        menu::Item,
        popover, scroll,
        widgets::{ButtonStyle, Buttons, Controls},
    },
};
use cupola::client::{host::HostId, session::Status};

/// The saved servers, as a modal.
pub(crate) struct Servers {
    workspace: Entity<Workspace>,
    root: WeakEntity<Cydonia>,
    /// The menu of the server it is keyed by.
    menu: ContextMenu<Self, HostId>,
    /// Why the last connection asked for here could not start.
    error: Option<SharedString>,
    focus: FocusHandle,
    _observed: Subscription,
}

impl Cydonia {
    /// Raise the list.
    pub(crate) fn ask_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machines) = machines::of(cx) else {
            return;
        };
        self.close_menu(cx);
        let workspace = self.workspace.clone();
        let root = cx.entity().downgrade();
        self.toggle_modal(window, cx, move |_, cx| Servers {
            _observed: cx.observe(&machines, |_, _, cx| cx.notify()),
            workspace,
            root,
            menu: ContextMenu::default(),
            error: None,
            focus: cx.focus_handle(),
        });
    }
}

impl Servers {
    /// One server: its target, a spinner while it connects, the switch that
    /// connects and disconnects it, then its menu.
    fn row(
        &self,
        server: Server,
        first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = Theme::of(cx).clone();
        let id = server.id;
        let place = server.place.clone().unwrap_or_else(|| server.name.clone());
        let on = server.status != Status::Disconnected;
        let connecting = matches!(server.status, Status::Connecting | Status::Reconnecting);
        let switch = div()
            .id(SharedString::from(format!("server-switch-{id}")))
            .flex_none()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(machines) = machines::of(cx) else {
                    return;
                };
                if on {
                    machines.update(cx, |machines, cx| machines.disconnect(id, cx));
                } else {
                    let connected = machines.update(cx, |machines, cx| machines.connect(id, cx));
                    this.error = connected.err().map(|error| format!("{error:#}").into());
                }
                cx.notify();
            }))
            .child(theme.toggle(on));
        let more = menu::button(
            format!("server-menu-{id}"),
            icons::layout::Ellipsis,
            menu::Reveal::Always,
            self.menu.key() == Some(&id),
            cx,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.toggle_menu(
                id,
                Place::BelowEnd,
                move |_, _, _| {
                    vec![menu::row(
                        Item::action("Remove Server\u{2026}"),
                        move |this: &mut Self, window, cx| this.remove(id, window, cx),
                    )]
                },
                window,
                cx,
            );
        }));
        let more = self.menu_trigger(more, id, cx).children(self.menu_here(
            &id,
            format!("server-menu-card-{id}"),
            window,
            cx,
        ));
        list::controls(&theme, first)
            .child(div().flex_1().min_w_0().truncate().child(place))
            .children(connecting.then(|| {
                loaders::mini_gradient_spinner(
                    SharedString::from(format!("server-connecting-{id}")),
                    2.5,
                    Painter::of(cx),
                    cx,
                )
            }))
            .child(switch)
            .child(more)
            .into_any_element()
    }

    /// Ask to remove server `id`, once the delete question is answered.
    fn remove(&mut self, id: HostId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(server) = machines::of(cx).and_then(|machines| {
            machines
                .read(cx)
                .listed()
                .into_iter()
                .find(|server| server.id == id)
        }) else {
            return;
        };
        let place = server.place.unwrap_or(server.name);
        let open = self
            .workspace
            .read(cx)
            .projects
            .iter()
            .filter(|project| project.machine == Machine::Saved(id))
            .count();
        let _ = self.root.update(cx, |root, cx| {
            root.ask_delete_server(id, place, open, window, cx)
        });
    }
}

impl MenuHost for Servers {
    type Key = HostId;

    fn menu(&self) -> &ContextMenu<Self, HostId> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, HostId> {
        &mut self.menu
    }
}

impl EventEmitter<DismissEvent> for Servers {}

impl Focusable for Servers {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Servers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let servers: Vec<Server> = machines::of(cx)
            .map(|machines| machines.read(cx).listed())
            .unwrap_or_default()
            .into_iter()
            .filter(|server| server.place.is_some())
            .collect();
        let rows: Vec<gpui::AnyElement> = servers
            .into_iter()
            .enumerate()
            .map(|(ix, server)| self.row(server, ix == 0, window, cx))
            .collect();
        let body = match rows.is_empty() {
            true => popover::dialog_body(&theme, "No saved servers.").into_any_element(),
            false => list::inset(&theme)
                .child(
                    div()
                        .id("servers-list")
                        .max_h(px(320.))
                        .map(|el| scroll::scrolls(el, scroll::Axes::Vertical))
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                .into_any_element(),
        };
        let add = theme
            .button("Connect to a Server\u{2026}", ButtonStyle::Secondary, None)
            .id("servers-connect")
            .on_click(cx.listener(|this, _, window, cx| {
                let _ = this
                    .root
                    .update(cx, |root, cx| root.ask_connect(window, cx));
            }))
            .into_any_element();
        let dialog = Dialog {
            id: "servers-dialog",
            wide: true,
            title: popover::dialog_title(&theme, "Servers").into_any_element(),
            body: [body]
                .into_iter()
                .chain(
                    self.error
                        .clone()
                        .map(|why| form::error(&theme, why).into_any_element()),
                )
                .collect(),
            answers: dialog::answers(
                &theme,
                "servers",
                Some(add),
                None,
                "Done",
                Some(Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))),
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
