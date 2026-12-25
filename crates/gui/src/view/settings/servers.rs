//! The MCP servers the user adds, and how each stands. One is added, changed
//! and signed in to in [`ConnectMcp`].

use crate::view::{
    kit::{add, form},
    modals::mcp_server::ConnectMcp,
    settings::{SettingsWindow, group, note},
};
use bezel::{
    gpui::{AnyElement, Context, SharedString, Task, Window, div, prelude::*},
    theme::{TextStyle, Theme},
    ui::{
        icons,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons, Controls, Scaffolding},
    },
};
use runtime::{
    agent::{acp, mcp::McpServer},
    gateway::{Gateway, Status},
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Servers {
    /// How each server answered, by its name. One not here is being asked.
    standing: HashMap<String, Status>,
    /// Each server as it was when last asked, and the question out to it.
    asking: HashMap<String, (McpServer, Task<()>)>,
    error: Option<SharedString>,
}

impl SettingsWindow {
    /// Show the dialog `build` makes over this window.
    fn connect_server(
        &mut self,
        build: impl FnOnce(&mut Context<ConnectMcp>) -> ConnectMcp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modals.update(cx, |modals, cx| {
            modals.toggle(window, cx, |_, cx| build(cx))
        });
    }

    /// Ask every enabled server how it stands.
    pub(super) fn load_servers(&mut self, cx: &mut Context<Self>) {
        Gateway::get().reload();
        for server in Gateway::get().servers() {
            if server.enabled {
                self.ask_server(server, cx);
            }
        }
    }

    /// Ask the servers that changed since they were asked, and those that
    /// wanted a sign-in.
    pub(super) fn ask_changed(&mut self, cx: &mut Context<Self>) {
        for server in Gateway::get().servers() {
            let asked = self.servers.asking.get(&server.name);
            let same = asked.is_some_and(|(asked, _)| *asked == server);
            let standing = self.servers.standing.get(&server.name);
            if server.enabled && (!same || standing == Some(&Status::SignIn)) {
                self.ask_server(server, cx);
            }
        }
        cx.notify();
    }

    fn ask_server(&mut self, server: McpServer, cx: &mut Context<Self>) {
        let name = server.name.clone();
        self.servers.standing.remove(&name);
        let asked = name.clone();
        let answer = acp::runtime().spawn(async move { Gateway::get().check(&asked, None).await });
        let landed = name.clone();
        let task = cx.spawn(async move |this, cx| {
            let status = answer
                .await
                .unwrap_or_else(|why| Status::Failed(why.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.servers.standing.insert(landed, status);
                cx.notify();
            });
        });
        self.servers.asking.insert(name, (server, task));
        cx.notify();
    }

    /// Keep what a change to the servers came to, and show why one failed.
    fn servers_changed(&mut self, changed: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.servers.error = changed.err().map(|why| format!("{why:#}").into());
        cx.notify();
    }

    pub(super) fn servers_group(&self, cx: &Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let servers = Gateway::get().servers();
        let rows: Vec<AnyElement> = servers
            .iter()
            .enumerate()
            .map(|(ix, server)| self.server_row(ix, server, &theme, cx))
            .collect();
        group(&theme, "Your servers", false)
            .child(
                theme
                    .group_box()
                    .when(rows.is_empty(), |el| {
                        el.child(note(
                            &theme,
                            "MCP servers added here are offered to every agent.",
                            true,
                        ))
                    })
                    .children(rows)
                    .child(
                        theme.card_row(false).child(
                            add::row(
                                "add-mcp-server",
                                "Add Server",
                                theme.text_muted,
                                TextStyle::Body,
                                &theme,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.connect_server(|cx| ConnectMcp::new(None, cx), window, cx);
                                },
                            )),
                        ),
                    ),
            )
            .children(
                self.servers
                    .error
                    .clone()
                    .map(|why| form::error(&theme, why)),
            )
            .into_any_element()
    }

    /// One server: its name over how it stands and where it is, and what can
    /// be done about it.
    fn server_row(
        &self,
        ix: usize,
        server: &McpServer,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let standing = self.servers.standing.get(&server.name);
        let stands = match (server.enabled, standing) {
            (false, _) => "Off".to_owned(),
            (true, None) => "Connecting…".to_owned(),
            (true, Some(Status::Connected { tools: 1, .. })) => "1 tool".to_owned(),
            (true, Some(Status::Connected { tools, .. })) => format!("{tools} tools"),
            (true, Some(Status::SignIn)) => "Needs you to sign in".to_owned(),
            (true, Some(Status::Failed(why))) => format!("Not connected: {why}"),
        };
        let failed = server.enabled && matches!(standing, Some(Status::Failed(_)));
        let blurb = div()
            .truncate()
            .when(failed, |el| el.text_color(theme.danger))
            .child(format!("{stands} · {}", server.address()));
        let sign_in = (server.enabled && matches!(standing, Some(Status::SignIn))).then(|| {
            let name = server.name.clone();
            theme
                .button("Sign In", ButtonStyle::Prominent, None)
                .id(("mcp-sign-in", ix))
                .flex_none()
                .on_click(cx.listener(move |this, _, window, cx| {
                    let name = name.clone();
                    this.connect_server(|cx| ConnectMcp::sign_in_to(name, cx), window, cx);
                }))
        });
        let sign_out = matches!(
            standing,
            Some(Status::Connected {
                signed_in: true,
                ..
            })
        )
        .then(|| {
            let server = server.clone();
            theme
                .button("Sign Out", ButtonStyle::Ghost, None)
                .id(("mcp-sign-out", ix))
                .flex_none()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let out = Gateway::get().sign_out(&server.name);
                    this.servers_changed(out, cx);
                    this.ask_server(server.clone(), cx);
                }))
        });
        // A command is changed in `mcp.toml` alone.
        let edit = server.url.is_some().then(|| {
            let server = server.clone();
            theme
                .icon_button(icons::text::Pencil, ButtonStyle::Ghost, None)
                .id(("mcp-edit", ix))
                .flex_none()
                .with_tooltip(|window, cx| Tooltip::text("Edit", window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let server = Some(server.clone());
                    this.connect_server(|cx| ConnectMcp::new(server, cx), window, cx);
                }))
        });
        let (removed, flipped) = (server.name.clone(), server.clone());
        theme
            .card_row(ix == 0)
            .child(form::titled(theme, server.name.clone(), blurb, true))
            .children(sign_in)
            .children(sign_out)
            .children(edit)
            .child(
                theme
                    .icon_button(icons::files::Trash, ButtonStyle::Ghost, None)
                    .id(("mcp-remove", ix))
                    .flex_none()
                    .with_tooltip(|window, cx| Tooltip::text("Remove", window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let gone = Gateway::get().remove(&removed);
                        this.servers.asking.remove(&removed);
                        this.servers_changed(gone, cx);
                    })),
            )
            .child(
                div()
                    .id(("mcp-enabled", ix))
                    .flex_none()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let server = McpServer {
                            enabled: !flipped.enabled,
                            ..flipped.clone()
                        };
                        let kept = Gateway::get().put(server.clone(), Some(&server.name));
                        this.servers_changed(kept, cx);
                        if server.enabled {
                            this.ask_server(server, cx);
                        }
                    }))
                    .child(theme.toggle(server.enabled)),
            )
            .into_any_element()
    }
}
