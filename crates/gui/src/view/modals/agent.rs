//! The agent modal: one identity's blob, name, workspace, program and that
//! program's choices, for a new identity or one already kept. Nothing is
//! written until Save.

use crate::{
    model::{host::Host, project::Machine, session::SessionId, workspace::Workspace},
    view::{
        kit::{
            dialog::{Dialog, answers},
            form,
            switch::{Switch, SwitchId},
        },
        window::{
            reach::InWindow,
            root::{Cydonia, EditAgent},
        },
    },
};
use bezel::{
    agent::{Face, mascot},
    gpui::{
        App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding,
        SharedString, Subscription, WeakEntity, Window, actions, div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        combobox::{Combobox, ComboboxEvent},
        input::{FieldEvent, TextField},
        popover,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons, Layout},
    },
};
use cydonia_acp::proto::SessionConfigOptionValue;
use protocol::{
    agent::{Agent, Interactive},
    choices::Choices,
};
use runtime::{
    identity::{
        Avatar, Identity, Shelf, Store as _,
        launch::{Creation, Launch as _},
    },
    preferences as session_preferences,
};
use std::path::PathBuf;

/// Claimed on the name field, so `enter` saves.
const AGENT_CONTEXT: &str = "CydoniaAgent";

actions!(cydonia_agent, [SaveAgent]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", SaveAgent, Some(AGENT_CONTEXT))]
}

/// An identity being made or changed, as a modal.
pub(crate) struct AgentModal {
    /// What Save writes, but for the name and a new identity's handle, which
    /// are the fields'.
    draft: Identity,
    /// Whether `draft` is kept already.
    kept: bool,
    /// The session a new identity is made from, which saving makes its.
    from: Option<u64>,
    /// The sidebar's team a new identity is put in.
    team: Option<String>,
    name: Entity<TextField>,
    /// A new identity's handle as typed; left empty, the one its name makes.
    handle: Entity<TextField>,
    /// The workspaces on offer, index for index with `workspace`'s rows.
    workspaces: Vec<PathBuf>,
    workspace: Entity<Combobox>,
    /// The installed programs, index for index with `program`'s rows.
    programs: Vec<Agent>,
    program: Entity<Combobox>,
    creation: Entity<Combobox>,
    terminal_command: Entity<TextField>,
    terminal_args: Entity<TextField>,
    terminal_env: Entity<TextField>,
    terminal_expanded: bool,
    /// What the program offers in the workspace, one picker each.
    switches: Vec<(Switch, Entity<Combobox>)>,
    /// What was wrong last time. The modal stays open while there is one.
    error: Option<SharedString>,
    workspace_model: Entity<Workspace>,
    root: WeakEntity<Cydonia>,
    _pickers: [Subscription; 4],
    _switches: Vec<Subscription>,
}

impl Cydonia {
    /// Raise the modal: on the identity [`EditAgent::id`] names, or on a new
    /// one where it names none.
    pub(crate) fn edit_agent_action(
        &mut self,
        edit: &EditAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.read(cx).settings.features.sessions {
            return;
        }
        self.commit(cx);
        self.close_menu(cx);
        let workspace = self.workspace.clone();
        let root = cx.entity().downgrade();
        let (id, from, home) = (edit.id.clone(), edit.from, edit.workspace.clone());
        let team = edit.team.clone();
        self.toggle_modal(window, cx, |window, cx| {
            let mut modal = AgentModal::new(id.as_deref(), from, home, workspace, root, window, cx);
            modal.team = team;
            modal
        });
    }
}

impl AgentModal {
    fn new(
        id: Option<&str>,
        from: Option<u64>,
        home: Option<PathBuf>,
        workspace_model: Entity<Workspace>,
        root: WeakEntity<Cydonia>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace = workspace_model.read(cx);
        let held = id.and_then(|id| workspace.identity(id)).cloned();
        let kept = held.is_some();
        let programs = workspace.settings.agents.clone();
        let mut workspaces: Vec<PathBuf> = workspace
            .projects
            .iter()
            .filter(|project| project.machine == Machine::Local)
            .map(|project| project.path.clone())
            .collect();
        let seed = from
            .filter(|_| !kept)
            .and_then(|session| workspace.session(SessionId::local(session), cx))
            .map(|chat| {
                let choices =
                    session_preferences::load(&chat.cwd, &chat.entry, chat.record.as_deref());
                Identity::new(
                    &chat.entry.name,
                    chat.cwd.clone(),
                    chat.entry.reference(),
                    choices,
                )
            });
        let draft = held.or(seed).unwrap_or_else(|| {
            let cwd = home
                .or_else(|| {
                    workspace
                        .active_project()
                        .map(|project| project.path.clone())
                })
                .or_else(|| workspaces.first().cloned())
                .unwrap_or_default();
            let program = workspace
                .preferred_agent(cx)
                .map(|agent| agent.reference().to_owned())
                .unwrap_or_default();
            Identity::new("", cwd, &program, Choices::default())
        });
        // A kept identity's workspace stays on offer while its project is shut.
        if !draft.workspace.as_os_str().is_empty() && !workspaces.contains(&draft.workspace) {
            workspaces.push(draft.workspace.clone());
        }
        let name = form::field(AGENT_CONTEXT, draft.name.clone(), "name this agent…", cx);
        let handle = form::field(AGENT_CONTEXT, "", "", cx);
        let suggested = Identity::handle_for(&draft.name);
        handle.update(cx, |field, cx| field.set_placeholder(suggested, cx));
        let workspace = picker(
            workspaces
                .iter()
                .map(|path| path.display().to_string().into())
                .collect(),
            "Workspace",
            workspaces.iter().position(|path| *path == draft.workspace),
            cx,
        );
        let program = picker(
            programs
                .iter()
                .map(|agent| agent.name.clone().into())
                .collect(),
            "Program",
            programs
                .iter()
                .position(|agent| agent.reference() == draft.acp),
            cx,
        );
        let creation = picker(
            Creation::ALL
                .into_iter()
                .map(|mode| mode.to_string().into())
                .collect(),
            "Session",
            Creation::ALL
                .iter()
                .position(|mode| *mode == draft.creation),
            cx,
        );
        let terminal_command = form::field(
            AGENT_CONTEXT,
            draft
                .terminal
                .as_ref()
                .map(|launch| launch.command.clone())
                .unwrap_or_default(),
            "override interactive executable",
            cx,
        );
        let terminal_args = form::field(
            AGENT_CONTEXT,
            draft
                .terminal
                .as_ref()
                .map(|launch| serde_json::to_string(&launch.args).unwrap())
                .unwrap_or_default(),
            "arguments as a JSON list: []",
            cx,
        );
        let terminal_env = form::field(
            AGENT_CONTEXT,
            draft
                .terminal
                .as_ref()
                .map(|launch| serde_json::to_string(&launch.env).unwrap())
                .unwrap_or_default(),
            "environment as JSON: {}",
            cx,
        );
        let pickers = [
            // The handle a new agent's name makes follows it as it is typed.
            cx.subscribe(&name, |this, name, event: &FieldEvent, cx| {
                if matches!(event, FieldEvent::Changed(_)) {
                    let suggested = Identity::handle_for(name.read(cx).content());
                    this.handle
                        .update(cx, |field, cx| field.set_placeholder(suggested, cx));
                }
            }),
            cx.subscribe_in(&creation, window, |this, _, event, _, cx| {
                let ComboboxEvent::Selected(at) = event;
                this.draft.creation = Creation::ALL[*at];
                cx.notify();
            }),
            cx.subscribe_in(&workspace, window, |this, _, event, window, cx| {
                let ComboboxEvent::Selected(at) = event;
                if let Some(path) = this.workspaces.get(*at) {
                    this.draft.workspace = path.clone();
                    this.offer(window, cx);
                }
            }),
            cx.subscribe_in(&program, window, |this, _, event, window, cx| {
                let ComboboxEvent::Selected(at) = event;
                if let Some(agent) = this.programs.get(*at) {
                    this.draft.acp = agent.reference().to_owned();
                    // Another program's choices name options this one lacks.
                    this.draft.choices = Choices::default();
                    this.offer(window, cx);
                }
            }),
        ];
        let mut modal = Self {
            draft,
            kept,
            from: from.filter(|_| !kept),
            team: None,
            name,
            handle,
            workspaces,
            workspace,
            programs,
            program,
            creation,
            terminal_command,
            terminal_args,
            terminal_env,
            terminal_expanded: false,
            switches: Vec::new(),
            error: None,
            workspace_model,
            root,
            _pickers: pickers,
            _switches: Vec::new(),
        };
        modal.offer(window, cx);
        modal
    }

    /// Build a picker per switch the program offers in the workspace, on the
    /// draft's choices.
    fn offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(agent) = self
            .programs
            .iter()
            .find(|agent| agent.reference() == self.draft.acp)
        else {
            self.switches.clear();
            self._switches.clear();
            cx.notify();
            return;
        };
        let offers = Host::offers(cx, Machine::Local, &self.draft.workspace, agent)
            .with(&self.draft.choices);
        let mut events = Vec::new();
        self.switches = Switch::of(&offers)
            .into_iter()
            .map(|switch| {
                let current = switch
                    .options
                    .iter()
                    .position(|option| Some(&option.id) == switch.current.as_ref());
                let combobox = picker(
                    switch
                        .options
                        .iter()
                        .map(|option| option.name.clone())
                        .collect(),
                    switch.name.clone(),
                    current,
                    cx,
                );
                let (id, options) = (switch.id.clone(), switch.options.clone());
                events.push(
                    cx.subscribe_in(&combobox, window, move |this, _, event, _, cx| {
                        let ComboboxEvent::Selected(at) = event;
                        if let Some(option) = options.get(*at) {
                            this.choose(&id, option.id.to_string());
                            cx.notify();
                        }
                    }),
                );
                (switch, combobox)
            })
            .collect();
        self._switches = events;
        cx.notify();
    }

    fn choose(&mut self, switch: &SwitchId, value: String) {
        match switch {
            SwitchId::Mode => self.draft.choices.mode = Some(value),
            SwitchId::Config(config) => {
                self.draft.choices.config.insert(
                    config.to_string(),
                    SessionConfigOptionValue::ValueId {
                        value: value.into(),
                    },
                );
            }
        }
    }

    fn reroll(&mut self, cx: &mut Context<Self>) {
        self.draft.avatar = Avatar::random();
        cx.notify();
    }

    fn save(&mut self, _: &SaveAgent, _: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).content().trim().to_owned();
        let typed = self.handle.read(cx).content().trim().to_owned();
        let handle = match typed.is_empty() {
            true => String::new(),
            false => Identity::handle_for(&typed),
        };
        let refused = match () {
            _ if name.is_empty() => Some("Name the agent."),
            _ if !self.kept && !handle.is_empty() && Shelf::holds(&handle) => {
                Some("Another agent has that handle.")
            }
            _ if self.draft.workspace.as_os_str().is_empty() => {
                Some("Open a project for it to work in.")
            }
            _ if self.draft.acp.is_empty() => Some("Install an agent program first."),
            _ => None,
        };
        if let Some(why) = refused {
            self.error = Some(why.into());
            cx.notify();
            return;
        }
        let command = self.terminal_command.read(cx).content().trim().to_owned();
        let args = self.terminal_args.read(cx).content().trim().to_owned();
        let env = self.terminal_env.read(cx).content().trim().to_owned();
        let parsed =
            serde_json::from_str(if args.is_empty() { "[]" } else { &args }).and_then(|args| {
                serde_json::from_str(if env.is_empty() { "{}" } else { &env })
                    .map(|env| Interactive { command, args, env })
            });
        let overrides = match parsed {
            Ok(launch) => launch,
            Err(error) => {
                self.terminal_expanded = true;
                self.error = Some(format!("Terminal launch: {error}").into());
                cx.notify();
                return;
            }
        };
        if self.draft.creation != Creation::Gui
            && self
                .programs
                .iter()
                .find(|agent| agent.reference() == self.draft.acp)
                .and_then(|agent| {
                    Interactive::resolve(agent, &self.draft.choices, Some(&overrides))
                })
                .is_none()
        {
            self.error = Some("Set the agent's interactive executable.".into());
            cx.notify();
            return;
        }
        let terminal = if overrides.command.is_empty()
            && overrides.args.is_empty()
            && overrides.env.is_empty()
        {
            None
        } else {
            Some(overrides)
        };
        let identity = Identity {
            name,
            terminal,
            handle: match self.kept {
                true => self.draft.handle.clone(),
                false => handle,
            },
            ..self.draft.clone()
        };
        let (kept, from, team) = (self.kept, self.from, self.team.clone());
        let saved = self.workspace_model.update(cx, |workspace, cx| match kept {
            true => {
                workspace.update_identity(identity, cx);
                true
            }
            false => {
                let Some(made) = workspace.create_identity(identity, cx) else {
                    return false;
                };
                if let Some(session) = from {
                    workspace.give_session(SessionId::local(session), &made, cx);
                }
                if let Some(team) = team {
                    workspace.place_agent(&made, Some(&team), usize::MAX, cx);
                }
                true
            }
        });
        match saved {
            true => cx.emit(DismissEvent),
            false => {
                self.error = Some("The agent could not be written.".into());
                cx.notify();
            }
        }
    }

    /// Ask before removing the kept identity: the delete question takes this
    /// modal's place.
    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (self.draft.id.clone(), self.draft.name.clone());
        self.defer_window(window, cx, move |root, window, cx| {
            root.ask_delete_identity(id, name, window, cx)
        });
    }
}

impl InWindow for AgentModal {
    fn root(&self) -> &WeakEntity<Cydonia> {
        &self.root
    }
}

/// A select over `rows`, on the row at `chosen`.
fn picker(
    rows: Vec<SharedString>,
    placeholder: impl Into<SharedString>,
    chosen: Option<usize>,
    cx: &mut App,
) -> Entity<Combobox> {
    cx.new(|cx| {
        let combobox = Combobox::new(rows, placeholder, cx);
        match chosen {
            Some(at) => combobox.with_selection(at),
            None => combobox,
        }
    })
}

impl EventEmitter<DismissEvent> for AgentModal {}

impl Focusable for AgentModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for AgentModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let title = match self.kept {
            true => format!("Edit {}", self.draft.name),
            false => "New agent".to_owned(),
        };
        let handle = self.kept.then(|| {
            div()
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(format!("@{}", self.draft.handle))
        });
        let avatar = form::preview(
            div()
                .id("agent-avatar")
                .size(px(form::PREVIEW_SIZE))
                .cursor_pointer()
                .with_tooltip(|window, cx| Tooltip::text("Reroll", window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.reroll(cx)))
                .child(mascot(&Face::from(self.draft.avatar.0), 0.)),
            handle,
        );
        let fields = [
            Some(form::labelled(&theme, form::WIDE_LABEL, "Name", self.name.clone())),
            (!self.kept)
                .then(|| form::labelled(&theme, form::WIDE_LABEL, "Handle", self.handle.clone())),
            Some(form::labelled(&theme, form::WIDE_LABEL, "Workspace", self.workspace.clone())),
            Some(form::labelled(&theme, form::WIDE_LABEL, "Program", self.program.clone())),
            Some(form::labelled(&theme, form::WIDE_LABEL, "Session",
                div().id("agent-session-mode").child(self.creation.clone())
                    .with_tooltip(|window, cx| Tooltip::text("Choose on creation: the add button offers GUI or Terminal. Dragging creates a GUI session.", window, cx)))),
        ];
        let terminal_required = self.draft.creation != Creation::Gui
            && self
                .programs
                .iter()
                .find(|agent| agent.reference() == self.draft.acp)
                .and_then(|agent| Interactive::resolve(agent, &self.draft.choices, None))
                .is_none();
        let terminal = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .when(terminal_required, |section| {
                section.child(form::labelled(
                    &theme,
                    form::WIDE_LABEL,
                    "Terminal",
                    self.terminal_command.clone(),
                ))
            })
            .child(
                theme
                    .collapsible_header("Advanced terminal settings", self.terminal_expanded)
                    .id("agent-terminal-settings")
                    .hover(|style| style.bg(theme.element_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.terminal_expanded = !this.terminal_expanded;
                        cx.notify();
                    })),
            )
            .when(self.terminal_expanded, |section| {
                section
                    .when(!terminal_required, |section| {
                        section.child(form::labelled(
                            &theme,
                            form::WIDE_LABEL,
                            "Terminal",
                            self.terminal_command.clone(),
                        ))
                    })
                    .child(form::labelled(
                        &theme,
                        form::WIDE_LABEL,
                        "Arguments",
                        self.terminal_args.clone(),
                    ))
                    .child(form::labelled(
                        &theme,
                        form::WIDE_LABEL,
                        "Environment",
                        self.terminal_env.clone(),
                    ))
            });
        let switches = self.switches.iter().map(|(switch, combobox)| {
            form::labelled(&theme, form::WIDE_LABEL, &switch.name, combobox.clone())
        });
        let remove = self.kept.then(|| {
            theme
                .button("Remove", ButtonStyle::Destructive, None)
                .id("agent-remove")
                .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx)))
        });
        let answers = div()
            .flex()
            .flex_row()
            .items_end()
            .children(remove)
            .child(div().flex_1())
            .child(answers(
                &theme,
                "agent",
                None,
                Some(Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))),
                "Save",
                Some(Box::new(cx.listener(|this, _, window, cx| {
                    this.save(&SaveAgent, window, cx)
                }))),
            ));
        // Over the buttons, so it shows however far the body is scrolled.
        let answers = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(
                self.error
                    .clone()
                    .map(|why| form::error(&theme, why).into_any_element()),
            )
            .child(answers);
        let dialog = Dialog {
            id: "agent-dialog",
            wide: true,
            title: popover::dialog_title(&theme, title).into_any_element(),
            body: [avatar.into_any_element()]
                .into_iter()
                .chain(fields.into_iter().flatten())
                .chain([terminal.into_any_element()])
                .chain(
                    (!self.switches.is_empty())
                        .then(|| popover::divider(&theme).into_any_element()),
                )
                .chain(switches)
                .collect(),
            answers: answers.into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        );
        div().on_action(cx.listener(Self::save)).child(dialog)
    }
}
