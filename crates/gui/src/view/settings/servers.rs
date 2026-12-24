//! The MCP servers the user adds: how each stands, and the dialog one is
//! added or changed in.

use crate::view::{
    kit::{add, dialog::Dialog, form},
    settings::{SettingsWindow, group, labelled, note},
};
use bezel::{
    gpui::{
        AnyElement, Context, Entity, Focusable as _, KeyBinding, SharedString, Task, Window,
        actions, div, prelude::*,
    },
    theme::{TextStyle, Theme},
    ui::{
        icons,
        input::TextField,
        popover::{self, DialogActions},
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons, Controls, Scaffolding},
    },
};
use runtime::{
    agent::{acp, mcp::McpServer},
    gateway::{Gateway, Status},
};
use std::collections::HashMap;

/// Claimed on the dialog's fields, so `enter` saves.
const SERVER_CONTEXT: &str = "CydoniaMcpServer";

actions!(cydonia_mcp_server, [SaveServer]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", SaveServer, Some(SERVER_CONTEXT))]
}

/// A server being added, or changed where `replaces` names it.
struct Editing {
    replaces: Option<McpServer>,
    name: Entity<TextField>,
    address: Entity<TextField>,
    error: Option<SharedString>,
}

#[derive(Default)]
pub(super) struct Servers {
    /// How each server answered, by its name. One not here is being asked.
    standing: HashMap<String, Status>,
    /// The question out to each server.
    asking: HashMap<String, Task<()>>,
    /// The sign-in the browser is out on, and whose.
    signing: Option<(String, Task<()>)>,
    editing: Option<Editing>,
    error: Option<SharedString>,
}

impl SettingsWindow {
    /// Ask every enabled server how it stands.
    pub(super) fn load_servers(&mut self, cx: &mut Context<Self>) {
        Gateway::get().reload();
        for server in Gateway::get().servers() {
            if server.enabled {
                self.ask_server(server.name, cx);
            }
        }
    }

    fn ask_server(&mut self, name: String, cx: &mut Context<Self>) {
        self.servers.standing.remove(&name);
        let asked = name.clone();
        let answer = acp::runtime().spawn(async move { Gateway::get().check(&asked).await });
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
        self.servers.asking.insert(name, task);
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
                                    this.edit_server(None, window, cx);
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
        let signing = self
            .servers
            .signing
            .as_ref()
            .is_some_and(|(name, _)| *name == server.name);
        let stands = match (server.enabled, standing) {
            (false, _) => "Off".to_owned(),
            (true, _) if signing => "Signing in, in your browser".to_owned(),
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
                .on_click(cx.listener(move |this, _, _, cx| this.sign_in(name.clone(), cx)))
        });
        let sign_out = matches!(
            standing,
            Some(Status::Connected {
                signed_in: true,
                ..
            })
        )
        .then(|| {
            let name = server.name.clone();
            theme
                .button("Sign Out", ButtonStyle::Ghost, None)
                .id(("mcp-sign-out", ix))
                .flex_none()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let out = Gateway::get().sign_out(&name);
                    this.servers_changed(out, cx);
                    this.ask_server(name.clone(), cx);
                }))
        });
        let (edited, removed, flipped) = (server.clone(), server.name.clone(), server.clone());
        theme
            .card_row(ix == 0)
            .child(labelled(theme, server.name.clone(), blurb, true))
            .children(sign_in)
            .children(sign_out)
            .child(
                theme
                    .icon_button(icons::text::Pencil, ButtonStyle::Ghost, None)
                    .id(("mcp-edit", ix))
                    .flex_none()
                    .with_tooltip(|window, cx| Tooltip::text("Edit", window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_server(Some(edited.clone()), window, cx);
                    })),
            )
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
                        let name = server.name.clone();
                        let on = server.enabled;
                        let kept = Gateway::get().put(server, Some(&name));
                        this.servers_changed(kept, cx);
                        if on {
                            this.ask_server(name, cx);
                        }
                    }))
                    .child(theme.toggle(server.enabled)),
            )
            .into_any_element()
    }

    /// Open the server's sign-in page in the browser, and ask the server again
    /// once the browser is back.
    fn sign_in(&mut self, name: String, cx: &mut Context<Self>) {
        self.servers.error = None;
        let asked = name.clone();
        let begun = acp::runtime().spawn(async move { Gateway::get().sign_in(&asked).await });
        let landed = name.clone();
        let task = cx.spawn(async move |this, cx| {
            let done = async {
                let sign_in = begun.await??;
                cx.update(|cx| cx.open_url(&sign_in.url));
                sign_in.done.await?.map_err(anyhow::Error::msg)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.servers.signing = None;
                this.servers_changed(done, cx);
                this.ask_server(landed, cx);
            });
        });
        self.servers.signing = Some((name, task));
        cx.notify();
    }

    fn edit_server(
        &mut self,
        replaces: Option<McpServer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, address) = replaces
            .as_ref()
            .map(|server| (server.name.clone(), server.address()))
            .unwrap_or_default();
        let name = form::field(SERVER_CONTEXT, name, "linear", cx);
        let address = form::field(
            SERVER_CONTEXT,
            address,
            "https://example.com/mcp, or npx some-server",
            cx,
        );
        name.focus_handle(cx).focus(window, cx);
        self.servers.editing = Some(Editing {
            replaces,
            name,
            address,
            error: None,
        });
        cx.notify();
    }

    pub(super) fn save_server(&mut self, _: &SaveServer, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &mut self.servers.editing else {
            return;
        };
        let typed = McpServer::parse(
            editing.name.read(cx).content(),
            editing.address.read(cx).content(),
        );
        let kept = typed.and_then(|mut server| {
            let old = editing.replaces.as_ref();
            if let Some(old) = old {
                server.enabled = old.enabled;
                server.id = old.id.clone();
            }
            let (name, on) = (server.name.clone(), server.enabled);
            Gateway::get().put(server, old.map(|old| old.name.as_str()))?;
            Ok((name, on))
        });
        match kept {
            Ok((name, on)) => {
                self.servers.editing = None;
                if on {
                    self.ask_server(name, cx);
                }
            }
            Err(why) => editing.error = Some(format!("{why:#}").into()),
        }
        cx.notify();
    }

    /// The dialog a server is added or changed in, while it is up.
    pub(super) fn server_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editing = self.servers.editing.as_ref()?;
        let theme = Theme::of(cx).clone();
        let (title, answer) = match editing.replaces {
            Some(_) => ("Edit MCP server", "Save"),
            None => ("Add MCP server", "Add"),
        };
        let field = |label, field: &Entity<TextField>| {
            form::labelled(&theme, form::WIDE_LABEL, label, field.clone())
        };
        let dismiss = |this: &mut Self, cx: &mut Context<Self>| {
            this.servers.editing = None;
            cx.notify();
        };
        Some(
            Dialog {
                id: "mcp-server-dialog",
                wide: true,
                title: popover::dialog_title(&theme, title).into_any_element(),
                body: [
                    field("Name", &editing.name),
                    field("Address", &editing.address),
                    popover::dialog_body(
                        &theme,
                        "A URL, or the command that starts it. KEY=value before a command sets its environment.",
                    )
                    .into_any_element(),
                ]
                .into_iter()
                .chain(
                    editing
                        .error
                        .clone()
                        .map(|why| form::error(&theme, why).into_any_element()),
                )
                .collect(),
                actions: DialogActions::new("mcp-server", answer)
                    .cancel(cx.listener(move |this, _, _, cx| dismiss(this, cx)))
                    .on_confirm(cx.listener(|this, _, window, cx| {
                        this.save_server(&SaveServer, window, cx);
                    }))
                    .into_any_element(),
            }
            .show(
                &theme,
                window,
                cx.listener(move |this, _, _, cx| dismiss(this, cx)),
                cx,
            ),
        )
    }
}
