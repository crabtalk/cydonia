//! The agent modal: one identity's blob, name, workspace, program and that
//! program's choices, for a new identity or one already kept. Nothing is
//! written until Save.

use crate::{
    model::{
        host::{Answered as _, Host},
        project::Machine,
        session::SessionId,
        workspace::Workspace,
    },
    view::{
        kit::{
            dialog::Dialog,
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
    theme::Theme,
    ui::{
        combobox::{Combobox, ComboboxEvent},
        input::{FieldEvent, TextField},
        popover,
        popover::DialogActions,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons, Layout},
    },
};
use cydonia_acp::proto::SessionConfigOptionValue;
use protocol::{
    agent::{Agent, Avatar, Creation, Identity, Interactive},
    choices::Choices,
};
use runtime::identity::launch::Launch as _;
use std::path::PathBuf;

/// Claimed on the name field, so `enter` saves.
const AGENT_CONTEXT: &str = "CydoniaAgent";

actions!(cydonia_agent, [SaveAgent]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", SaveAgent, Some(AGENT_CONTEXT))]
}

/// An identity being made or changed, as a modal.
pub(crate) struct AgentModal {
    /// The machine that keeps it, whose projects and programs are on offer.
    machine: Machine,
    /// What Save writes, but for the name and the handle, which are the
    /// fields'.
    draft: Identity,
    /// Whether `draft` is kept already.
    kept: bool,
    /// The session a new identity is made from, which saving makes its.
    from: Option<u64>,
    /// The sidebar's team a new identity is put in.
    team: Option<String>,
    name: Entity<TextField>,
    /// The handle as typed; left empty, the one the name makes.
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
    /// Whether a Save waits for the machine's answer.
    saving: bool,
    workspace_model: Entity<Workspace>,
    root: WeakEntity<Cydonia>,
    _pickers: [Subscription; 4],
    _offers: Subscription,
    _switches: Vec<Subscription>,
}

impl Cydonia {
    /// Raise the modal: on the identity [`EditAgent::id`] names of those
    /// [`EditAgent::machine`] keeps, or on a new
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
        let edit = edit.clone();
        self.toggle_modal(window, cx, |window, cx| {
            AgentModal::new(edit, workspace, root, window, cx)
        });
    }
}

impl AgentModal {
    fn new(
        edit: EditAgent,
        workspace_model: Entity<Workspace>,
        root: WeakEntity<Cydonia>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let EditAgent {
            machine,
            id,
            from,
            workspace: home,
            team,
        } = edit;
        let workspace = workspace_model.read(cx);
        let held = id
            .and_then(|id| workspace.identity_on(machine, &id))
            .cloned();
        let kept = held.is_some();
        let programs = workspace.roster(machine).programs.clone();
        let mut workspaces: Vec<PathBuf> = workspace
            .projects
            .iter()
            .filter(|project| project.machine == machine)
            .map(|project| project.path.clone())
            .collect();
        let seed = from
            .filter(|_| !kept)
            .and_then(|session| {
                workspace.session(
                    SessionId {
                        machine,
                        id: session,
                    },
                    cx,
                )
            })
            .map(|chat| {
                Identity::new(
                    &chat.entry.name,
                    chat.cwd.clone(),
                    chat.entry.reference(),
                    chat.preferences.clone(),
                )
            });
        let draft = held.or(seed).unwrap_or_else(|| {
            let cwd = home
                .or_else(|| {
                    workspace
                        .active_project()
                        .filter(|project| project.machine == machine)
                        .map(|project| project.path.clone())
                })
                .or_else(|| workspaces.first().cloned())
                .unwrap_or_default();
            let program = match machine {
                Machine::Local => workspace.preferred_agent(cx),
                Machine::Saved(_) => programs.first().cloned(),
            }
            .map(|agent| agent.reference().to_owned())
            .unwrap_or_default();
            Identity::new("", cwd, &program, Choices::default())
        });
        // A kept identity's workspace stays on offer while its project is shut.
        if !draft.workspace.as_os_str().is_empty() && !workspaces.contains(&draft.workspace) {
            workspaces.push(draft.workspace.clone());
        }
        let name = form::field(AGENT_CONTEXT, draft.name.clone(), "name this agent…", cx);
        let handle = form::field(AGENT_CONTEXT, draft.handle.clone(), "", cx);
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
            // The handle the name makes follows it as it is typed.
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
        // Another machine's offers arrive after they are first asked for.
        let offers = cx.observe_in(&workspace_model, window, |this, _, window, cx| {
            if this.switches.is_empty() {
                this.offer(window, cx);
            }
        });
        let mut modal = Self {
            machine,
            draft,
            kept,
            from: from.filter(|_| !kept),
            team,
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
            saving: false,
            workspace_model,
            root,
            _pickers: pickers,
            _offers: offers,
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
        let offers =
            Host::offers(cx, self.machine, &self.draft.workspace, agent).with(&self.draft.choices);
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
        if self.saving {
            return;
        }
        let name = self.name.read(cx).content().trim().to_owned();
        let handle = self.handle.read(cx).content().trim().to_owned();
        let refused = match () {
            _ if name.is_empty() => Some("Name the agent."),
            _ if self.draft.workspace.as_os_str().is_empty() => {
                Some("Open a project for it to work in.")
            }
            _ if self.draft.acp.is_empty() => Some("Install an agent program first."),
            _ if !Host::connected(cx, self.machine) => Some("The server is not connected."),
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
            handle,
            ..self.draft.clone()
        };
        let (kept, machine, from, team) = (self.kept, self.machine, self.from, self.team.clone());
        self.saving = true;
        let saved = self.workspace_model.update(cx, |workspace, cx| {
            if kept {
                return workspace.update_identity(machine, identity, cx);
            }
            workspace.create_identity(machine, identity, cx).answered(
                workspace,
                cx,
                move |workspace, made, cx| {
                    let made = made?;
                    if let Some(id) = from {
                        workspace.give_session(SessionId { machine, id }, &made, cx);
                    }
                    if let Some(team) = team {
                        workspace.place_agent(&made, Some(&team), usize::MAX, cx);
                    }
                    Ok(())
                },
            )
        });
        saved
            .answered(self, cx, |this, saved, cx| {
                this.saving = false;
                match saved {
                    Ok(()) => cx.emit(DismissEvent),
                    Err(why) => {
                        this.error = Some(why.into());
                        cx.notify();
                    }
                }
            })
            .detach();
    }

    /// Ask before removing the kept identity: the delete question takes this
    /// modal's place.
    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (self.draft.id.clone(), self.draft.name.clone());
        let machine = self.machine;
        self.defer_window(window, cx, move |root, window, cx| {
            root.ask_delete_identity(machine, id, name, window, cx)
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
        let avatar = form::preview(
            div()
                .id("agent-avatar")
                .size(px(form::PREVIEW_SIZE))
                .cursor_pointer()
                .with_tooltip(|window, cx| Tooltip::text("Reroll", window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.reroll(cx)))
                .child(mascot(&Face::from(self.draft.avatar.0), 0.)),
        );
        let fields = [
            form::labelled(&theme, form::WIDE_LABEL, "Name", self.name.clone()),
            form::labelled(&theme, form::WIDE_LABEL, "Handle", self.handle.clone()),
            form::labelled(&theme, form::WIDE_LABEL, "Workspace", self.workspace.clone()),
            form::labelled(&theme, form::WIDE_LABEL, "Program", self.program.clone()),
            form::labelled(&theme, form::WIDE_LABEL, "Session",
                div().id("agent-session-mode").child(self.creation.clone())
                    .with_tooltip(|window, cx| Tooltip::text("Choose on creation: the add button offers GUI or Terminal. Dragging creates a GUI session.", window, cx))),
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
        let buttons = DialogActions::new("agent", "Save")
            .when_some(remove, |actions, remove| actions.leading(remove))
            .cancel(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_confirm(cx.listener(|this, _, window, cx| this.save(&SaveAgent, window, cx)));
        // Over the buttons, so it shows however far the body is scrolled.
        let actions = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(
                self.error
                    .clone()
                    .map(|why| form::error(&theme, why).into_any_element()),
            )
            .child(buttons);
        let dialog = Dialog {
            id: "agent-dialog",
            wide: true,
            title: popover::dialog_title(&theme, title).into_any_element(),
            body: [avatar.into_any_element()]
                .into_iter()
                .chain(fields)
                .chain([terminal.into_any_element()])
                .chain(
                    (!self.switches.is_empty())
                        .then(|| popover::divider(&theme).into_any_element()),
                )
                .chain(switches)
                .collect(),
            actions: actions.into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
            cx,
        );
        div().on_action(cx.listener(Self::save)).child(dialog)
    }
}
