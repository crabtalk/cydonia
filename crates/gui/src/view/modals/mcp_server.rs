//! An MCP server connected to, in one modal: its name and URL, then the
//! sign-in it asks for, then what it brought. One is added, changed or signed
//! in to here.
//!
//! A server being added is kept once it answers, so a modal dismissed before
//! that leaves none behind.

use crate::{
    model::{
        served::{self, ServedPage},
        workspace::Opening,
    },
    view::{
        kit::{dialog::Dialog, form},
        window::{menubar, root::Cydonia},
    },
};
use bezel::{
    gpui::{
        AnyElement, App, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
        Focusable, KeyBinding, SharedString, Task, Window, actions, div, prelude::*, px,
    },
    motion::Painter,
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        icons::{self, Icon},
        input::TextField,
        loaders,
        popover::{self, DialogActions},
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons as _, Layout as _, Scaffolding as _},
    },
};
use protocol::app;
use runtime::{
    agent::{acp, mcp::McpServer},
    gateway::{Asked, Gateway, Status},
};

/// Claimed on the modal's fields, so `enter` takes the step shown.
const SERVER_CONTEXT: &str = "CydoniaMcpServer";

actions!(cydonia_mcp_server, [Submit]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", Submit, Some(SERVER_CONTEXT))]
}

enum Step {
    Form,
    Reaching,
    SignIn,
    /// The server registers no client itself, and is given the user's.
    ClientId,
    /// The sign-in page the browser is out on.
    Browser(String),
    Connected {
        tools: usize,
        app: Option<app::App>,
    },
}

/// A request header: its name and its value.
struct Header {
    name: Entity<TextField>,
    value: Entity<TextField>,
}

pub(crate) struct ConnectMcp {
    /// The server being changed.
    replaces: Option<McpServer>,
    /// The agent that suggested the server.
    by: Option<String>,
    name: Entity<TextField>,
    url: Entity<TextField>,
    /// Whether the headers and the client ID are unfolded.
    advanced: bool,
    headers: Vec<Header>,
    client: Entity<TextField>,
    step: Step,
    /// The kept server the steps after the form are about.
    server: String,
    /// What was wrong last time.
    error: Option<SharedString>,
    /// Holds the focus while no field is up.
    focus: FocusHandle,
    /// The question out to the server, or to its sign-in.
    _asked: Task<()>,
}

impl Cydonia {
    /// Ask for an MCP server to add.
    pub(crate) fn ask_mcp_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        self.close_menu(cx);
        self.toggle_modal(window, cx, |_, cx| ConnectMcp::new(None, cx));
    }

    /// Ask for the MCP server at `url` the agent called `by` suggests, unless
    /// something else is being asked.
    pub(crate) fn suggest_mcp_server(
        &mut self,
        name: &str,
        url: &str,
        by: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.modals.read(cx).is_up() {
            return Err(
                "the user has another dialog open in Cydonia; suggest it again later".to_owned(),
            );
        }
        self.toggle_modal(window, cx, |_, cx| ConnectMcp::suggested(name, url, by, cx));
        Ok(())
    }

    /// Ask for the sign-in to the MCP server named `server`.
    pub(crate) fn ask_mcp_sign_in(
        &mut self,
        server: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_modal(window, cx, |_, cx| ConnectMcp::sign_in_to(server, cx));
    }
}

impl ConnectMcp {
    /// The form, for a new server or to change `replaces`.
    pub(crate) fn new(replaces: Option<McpServer>, cx: &mut Context<Self>) -> Self {
        let (name, url, client) = replaces
            .as_ref()
            .map(|server| {
                (
                    server.name.clone(),
                    server.address(),
                    server.client_id.clone().unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        let mut headers: Vec<Header> = replaces
            .iter()
            .flat_map(|server| &server.headers)
            .map(|(name, value)| Header::new(name, value, cx))
            .collect();
        let advanced = !headers.is_empty() || !client.is_empty();
        if headers.is_empty() {
            headers.push(Header::new("", "", cx));
        }
        Self {
            replaces,
            by: None,
            name: form::field(SERVER_CONTEXT, name, "linear", cx),
            url: form::field(SERVER_CONTEXT, url, "https://example.com/mcp", cx),
            advanced,
            headers,
            client: form::field(
                SERVER_CONTEXT,
                client,
                "Only if the server gave you one",
                cx,
            ),
            step: Step::Form,
            server: String::new(),
            error: None,
            focus: cx.focus_handle(),
            _asked: Task::ready(()),
        }
    }

    /// The form for a new server at `url`, suggested by the agent called `by`.
    fn suggested(name: &str, url: &str, by: &str, cx: &mut Context<Self>) -> Self {
        let this = Self {
            by: Some(by.to_owned()),
            ..Self::new(None, cx)
        };
        for (field, text) in [(&this.name, name), (&this.url, url)] {
            field.update(cx, |field, cx| field.set_content(text.to_owned(), cx));
        }
        this
    }

    /// The sign-in to the kept server named `server`.
    pub(crate) fn sign_in_to(server: String, cx: &mut Context<Self>) -> Self {
        Self {
            server,
            step: Step::SignIn,
            ..Self::new(None, cx)
        }
    }

    /// `enter`. A suggested server comes up unasked, perhaps under the user's
    /// typing, so its form takes the key only from one of its fields.
    fn enter(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        let unasked = self.by.is_some() && matches!(self.step, Step::Form);
        if !(unasked && self.focus.is_focused(window)) {
            self.submit(window, cx);
        }
    }

    /// What the step shown leads to.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.step {
            Step::Form => match self.replaces.clone() {
                Some(old) => self.save(old, cx),
                None => self.connect(window, cx),
            },
            Step::Reaching => {}
            Step::SignIn => self.sign_in(window, cx),
            Step::ClientId => self.keep_client(window, cx),
            Step::Browser(url) => cx.open_url(url),
            Step::Connected { app, .. } => {
                if let Some((app, page)) = app.as_ref().and_then(|app| Some((app, app.opens()?))) {
                    let id = ServedPage::id_of(&app.server, &page.tool);
                    cx.defer(move |cx| {
                        menubar::workspace(cx, |root, window, cx| {
                            root.open_app(&id, Opening::Kept, window, cx)
                        })
                    });
                }
                cx.emit(DismissEvent);
            }
        }
    }

    /// The server as the form has it.
    fn typed(&self, cx: &App) -> anyhow::Result<McpServer> {
        let mut server =
            McpServer::parse(self.name.read(cx).content(), self.url.read(cx).content())?;
        for header in &self.headers {
            let name = header.name.read(cx).content().trim().to_owned();
            let value = header.value.read(cx).content().trim().to_owned();
            if !name.is_empty() || !value.is_empty() {
                server.headers.insert(name, value);
            }
        }
        server.carried()?;
        let client = self.client.read(cx).content().trim();
        server.client_id = (!client.is_empty()).then(|| client.to_owned());
        Ok(server)
    }

    fn fail(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(why.into());
        cx.notify();
    }

    /// Keep the form in place of `old`.
    fn save(&mut self, old: McpServer, cx: &mut Context<Self>) {
        let kept = self.typed(cx).and_then(|server| {
            let server = McpServer {
                enabled: old.enabled,
                id: old.id,
                ..server
            };
            Gateway::get().put(server, Some(&old.name))
        });
        match kept {
            Ok(()) => cx.emit(DismissEvent),
            Err(why) => self.fail(format!("{why:#}"), cx),
        }
    }

    /// Reach the server the form names, and keep it where it answers.
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let server = match self.typed(cx) {
            Ok(server) => server,
            Err(why) => return self.fail(format!("{why:#}"), cx),
        };
        self.error = None;
        self.go(Step::Reaching, window, cx);
        self.server = server.name.clone();
        let asked = server.clone();
        let reached = acp::runtime().spawn(async move { Gateway::get().reach(asked).await });
        self._asked = cx.spawn_in(window, async move |this, cx| {
            let Ok(reached) = reached.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match Gateway::get().add(server, reached) {
                    Ok(status) => this.stands(status, Step::Form, window, cx),
                    Err(why) => {
                        this.stands(Status::Failed(format!("{why:#}")), Step::Form, window, cx)
                    }
                }
            });
        });
    }

    /// Show `status`, a failure as the error over `back`.
    fn stands(&mut self, status: Status, back: Step, window: &mut Window, cx: &mut Context<Self>) {
        match status {
            Status::Connected { tools, .. } => {
                let app = Gateway::get()
                    .apps()
                    .into_iter()
                    .find(|app| served::SHOWN && app.server == self.server);
                self.go(Step::Connected { tools, app }, window, cx);
            }
            Status::SignIn => self.go(Step::SignIn, window, cx),
            Status::Failed(why) => {
                self.error = Some(why.into());
                self.go(back, window, cx);
            }
        }
    }

    /// Show `step`, the focus on its field or on the modal.
    fn go(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = step;
        let reaching = matches!(self.step, Step::Reaching);
        let headers = self
            .headers
            .iter()
            .flat_map(|held| [&held.name, &held.value]);
        for field in [&self.name, &self.url, &self.client]
            .into_iter()
            .chain(headers)
        {
            field.update(cx, |field, cx| field.set_disabled(reaching, window, cx));
        }
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Open the server's sign-in page in the browser, and carry on once the
    /// browser is back.
    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let name = self.server.clone();
        let asked = name.clone();
        let asked = acp::runtime().spawn(async move { Gateway::get().sign_in(&asked).await });
        self._asked = cx.spawn_in(window, async move |this, cx| {
            let landed = async {
                let sign_in = match asked.await?? {
                    Asked::Begun(sign_in) => sign_in,
                    Asked::ClientId => {
                        return anyhow::Ok(None);
                    }
                };
                this.update_in(cx, |this, window, cx| {
                    cx.open_url(&sign_in.url);
                    this.go(Step::Browser(sign_in.url), window, cx);
                })?;
                sign_in.done.await?.map_err(anyhow::Error::msg)?;
                let status = acp::runtime()
                    .spawn(async move { Gateway::get().check(&name, None).await })
                    .await?;
                Ok(Some(status))
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| match landed {
                Ok(Some(status)) => this.stands(status, Step::SignIn, window, cx),
                Ok(None) => this.go(Step::ClientId, window, cx),
                Err(why) => {
                    this.stands(Status::Failed(format!("{why:#}")), Step::SignIn, window, cx)
                }
            });
        });
        cx.notify();
    }

    /// Keep the client ID typed, and sign in as it.
    fn keep_client(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let client = self.client.read(cx).content().trim().to_owned();
        if client.is_empty() {
            return self.fail("Paste the client ID the server gave you.", cx);
        }
        let server = Gateway::get()
            .servers()
            .into_iter()
            .find(|server| server.name == self.server);
        let Some(server) = server else {
            return cx.emit(DismissEvent);
        };
        let kept = Gateway::get().put(
            McpServer {
                client_id: Some(client),
                ..server
            },
            Some(&self.server),
        );
        match kept {
            Ok(()) => self.sign_in(window, cx),
            Err(why) => self.fail(format!("{why:#}"), cx),
        }
    }

    fn form(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let field = |label, field: &Entity<TextField>| {
            form::labelled(theme, form::WIDE_LABEL, label, field.clone())
        };
        let advanced = theme
            .collapsible_header("Advanced", self.advanced)
            .id("mcp-server-advanced")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced = !this.advanced;
                cx.notify();
            }))
            .into_any_element();
        let mut rows = vec![field("Name", &self.name), field("URL", &self.url), advanced];
        if self.advanced {
            let headers = div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children((0..self.headers.len()).map(|ix| self.header_row(ix, theme, cx)));
            rows.push(form::labelled(theme, form::WIDE_LABEL, "Headers", headers));
            rows.push(field("Client ID", &self.client));
        }
        if let Some(by) = &self.by {
            let note = format!("Suggested by {by}. Every agent you run will be offered its tools.");
            rows.push(popover::dialog_note(theme, note).into_any_element());
        }
        rows
    }

    /// A header's name and value, with a button that takes it away and one
    /// that adds another under it.
    fn header_row(&self, ix: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let header = &self.headers[ix];
        let button = |id: &'static str, icon: Icon, tip: &'static str| {
            theme
                .icon_button(icon, ButtonStyle::Ghost, None)
                .id((id, ix))
                .flex_none()
                .with_tooltip(move |window, cx| Tooltip::text(tip, window, cx))
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(div().w(px(120.)).flex_none().child(header.name.clone()))
            .child(div().flex_1().min_w_0().child(header.value.clone()))
            .child(
                button(
                    "mcp-header-remove",
                    icons::math::Minus.into(),
                    "Remove header",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.headers.remove(ix);
                    if this.headers.is_empty() {
                        this.headers.push(Header::new("", "", cx));
                    }
                    cx.notify();
                })),
            )
            .child(
                button("mcp-header-add", icons::math::Plus.into(), "Add header").on_click(
                    cx.listener(move |this, _, window, cx| {
                        let header = Header::new("", "", cx);
                        window.focus(&header.name.focus_handle(cx), cx);
                        this.headers.insert(ix + 1, header);
                        cx.notify();
                    }),
                ),
            )
            .into_any_element()
    }

    /// What the form asks for, or the step after it says.
    fn body(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let name = &self.server;
        match &self.step {
            Step::Form | Step::Reaching => self.form(theme, cx),
            Step::SignIn => vec![fact(
                theme,
                icons::glyph::Lock,
                format!("{name} needs you to sign in"),
                "Your browser opens its sign-in page. Cydonia keeps the sign-in, and your agents never see it.",
            )],
            Step::ClientId => {
                let redirect = Gateway::callback();
                let copied = redirect.clone();
                let redirect = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_style(TextStyle::Body)
                            .text_color(theme.text_muted)
                            .child(redirect),
                    )
                    .child(
                        theme
                            .button("Copy", ButtonStyle::Secondary, None)
                            .id("mcp-redirect-copy")
                            .flex_none()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                            }),
                    );
                vec![
                    fact(
                        theme,
                        icons::glyph::Lock,
                        format!("{name} needs a client ID"),
                        "Create one in the server's settings with this redirect address, then paste it here.",
                    ),
                    form::labelled(theme, form::WIDE_LABEL, "Redirect", redirect),
                    form::labelled(theme, form::WIDE_LABEL, "Client ID", self.client.clone()),
                ]
            }
            Step::Browser(_) => vec![fact(
                theme,
                icons::glyph::Lock,
                "Waiting for you in the browser",
                format!("Finish signing in to {name} there."),
            )],
            Step::Connected { tools, app } => {
                let brought = match tools {
                    1 => "1 tool".to_owned(),
                    tools => format!("{tools} tools"),
                };
                let offered = match app.is_none() && served::SHOWN {
                    true => "Offered to every agent you run. This server has no app.",
                    false => "Offered to every agent you run.",
                };
                app.iter()
                    .map(|app| {
                        let (title, pages) = match &app.pages[..] {
                            [page] => (&page.title, "Now".to_owned()),
                            pages => (&app.title, format!("{} pages, now", pages.len())),
                        };
                        fact(
                            theme,
                            icons::development::AppWindow,
                            title.clone(),
                            format!("{pages} under Apps in the sidebar."),
                        )
                    })
                    .chain([fact(theme, icons::layout::LayoutGrid, brought, offered)])
                    .collect()
            }
        }
    }

    /// The step's buttons.
    fn answers(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (no, yes): (Option<&'static str>, SharedString) = match &self.step {
            Step::Form | Step::Reaching => (
                Some("Cancel"),
                match (&self.replaces, &self.error) {
                    (Some(_), _) => "Save",
                    (None, Some(_)) => "Try Again",
                    (None, None) => "Add",
                }
                .into(),
            ),
            Step::SignIn | Step::ClientId => (Some("Not Now"), "Sign In".into()),
            Step::Browser(_) => (Some("Cancel"), "Open Browser Again".into()),
            Step::Connected { app, .. } => match app.as_ref().and_then(app::App::opens) {
                Some(page) => (Some("Done"), format!("Open {}", page.title).into()),
                None => (None, "Done".into()),
            },
        };
        let reaching = matches!(self.step, Step::Reaching);
        let waiting = reaching.then(|| {
            div()
                .mr_auto()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(loaders::mini_gradient_spinner(
                    "mcp-server-reaching",
                    2.5,
                    Painter::of(cx),
                    cx,
                ))
                .child(popover::dialog_note(theme, "Connecting\u{2026}"))
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .children(waiting)
            .children(no.map(|no| {
                theme
                    .button(no, ButtonStyle::Secondary, None)
                    .id("mcp-server-no")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            }))
            .child(
                DialogActions::new("mcp-server", yes).when(!reaching, |actions| {
                    actions.on_confirm(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                }),
            )
            .into_any_element()
    }
}

impl Header {
    fn new(name: &str, value: &str, cx: &mut App) -> Self {
        let field = form::field(SERVER_CONTEXT, name.to_owned(), "Header", cx);
        let hidden = form::secret(SERVER_CONTEXT, true, ["Show value", "Hide value"], cx);
        hidden.update(cx, |field, cx| field.set_content(value.to_owned(), cx));
        Self {
            name: field,
            value: hidden,
        }
    }
}

/// `title` over what it means, marked with `icon`.
fn fact(
    theme: &Theme,
    icon: impl Into<Icon>,
    title: impl Into<SharedString>,
    blurb: impl Into<SharedString>,
) -> AnyElement {
    theme
        .group_box()
        .child(
            theme
                .card_row(true)
                .child(theme.row_icon(icon))
                .child(form::titled(theme, title, blurb.into(), false)),
        )
        .into_any_element()
}

impl EventEmitter<DismissEvent> for ConnectMcp {}

impl Focusable for ConnectMcp {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (&self.step, &self.error) {
            (Step::Form, None) if self.by.is_some() => self.focus.clone(),
            (Step::Form, None) => self.name.focus_handle(cx),
            (Step::Form, Some(_)) => self.url.focus_handle(cx),
            (Step::ClientId, _) => self.client.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Render for ConnectMcp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let title: SharedString = match (&self.step, &self.replaces) {
            (Step::Connected { .. }, _) => format!("{} is connected", self.server).into(),
            (_, Some(_)) => "Edit MCP server".into(),
            (Step::Form | Step::Reaching, None) => "Add MCP server".into(),
            _ => format!("Sign in to {}", self.server).into(),
        };
        let dialog = Dialog {
            id: "mcp-server-dialog",
            wide: true,
            title: popover::dialog_title(&theme, title).into_any_element(),
            body: self
                .body(&theme, cx)
                .into_iter()
                .chain(
                    self.error
                        .clone()
                        .map(|why| form::error(&theme, why).into_any_element()),
                )
                .collect(),
            actions: self.answers(&theme, cx),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
            cx,
        );
        div()
            .track_focus(&self.focus)
            .key_context(SERVER_CONTEXT)
            .on_action(cx.listener(Self::enter))
            .child(dialog)
    }
}
