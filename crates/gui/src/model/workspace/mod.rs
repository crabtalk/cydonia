//! What the app *is*, as opposed to what it draws: the projects that are
//! open, the sessions running in them, and the appearance the user picked.
//!
//! Views hold an `Entity<Workspace>` and read it; they never own a copy of any
//! of this. A mutation here notifies, and whichever views are observing repaint
//! — so nothing has to remember to tell the chrome that a session appeared.
//!
//! Everything [`crate::model::state`] persists lives here and nowhere else, which is
//! why [`Workspace::save`] can take no arguments.

use crate::{
    agent,
    model::{
        article::Article,
        fonts,
        host::{Answered as _, Host},
        project::{Machine, Project, ProjectId, ProjectIds},
        session::{ChatSession, SessionId},
        settings::{self, Feature, Settings},
        skills::Skills,
        state::{self, State},
        update,
    },
};
use artifact::board::Board;
use bezel::{
    gpui::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, Task},
    theme::{AppExt as _, Brand, Tint, Vibrancy, appearance::AppearanceMode},
    ui::{AppExt as _, icons::Icon},
};
use canvas::Camera;
use cydonia_acp::proto::SessionConfigOptionValue;
use editor::AppExt as _;
use futures::StreamExt as _;
use markdown::AppExt as _;
use protocol::agent::{Agent, Roster};
use runtime::{Runtime, settings::Mcp, watch};
use skills::Harness;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

/// The wait before the first retry of agent icons; each retry doubles it.
const ICON_RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(5);

/// How many times icons are retried after the first pass.
const ICON_RETRIES: u32 = 6;

// The rest of `impl Workspace`, split by what each part touches rather than
// left as one 1500-line block. Every one of them continues this module's
// scope — see the note at the head of each.
mod apps;
mod articles;
mod boards;
mod canvases;
mod designs;
mod identities;
mod labels;
mod spaces;
mod tabs;
mod teams;
pub use sessions::AgentChoice;
pub use spaces::{Entry, Member, Showing, Space};
pub use tabs::{Opening, Slot};
mod order;
mod projects;
pub mod references;
mod sessions;
mod tables;

/// Commands the palette remembers running.
const RECENT_COMMANDS: usize = 20;

/// `/` commands remembered for each agent.
const SENT_COMMANDS: usize = 5;

/// A project was re-read off disk and something a pane was showing has been
/// replaced — see [`runtime::watch`].
///
/// What a view holds *about* an entry rather than the entry itself has to be
/// let go of here: a card's position is not that card's any more, and the
/// editor that had the caret is a different entity.
pub struct Reloaded;

/// A table's export failed, saying why.
pub struct ExportFailed {
    pub error: String,
}

/// A write to a board, a card's draft among them, did not land over another
/// writer's change and was dropped; the board is as that writer left it.
pub struct BoardRefused {
    pub project: ProjectId,
    pub board: String,
}

/// The performance section's figures: what is in memory right now.
pub struct Resident {
    pub projects: usize,
    pub articles: usize,
    /// Articles holding an open [`editor::Document`].
    pub documents: usize,
    /// Sessions whose transcript is in memory. A closed one's is dropped once
    /// its file matches, and read back when it is opened.
    pub sessions: usize,
    /// Transcript entries across those sessions.
    pub items: usize,
}

pub struct Workspace {
    pub settings: Settings,
    pub projects: Vec<Project>,
    pub active: Option<usize>,
    /// Every project path seen, open or not, and its id.
    ids: ProjectIds,
    pub appearance: AppearanceMode,
    pub cursor_blink: bool,
    /// Session ids are minted here and never reused, so a card's link to the
    /// session it opened stays unambiguous for the life of the process.
    /// The body size the type ladder is scaled against, in points.
    pub text_size: f32,
    pub article_font_size: Option<f32>,
    /// What terminals and file views are set at before either is zoomed.
    pub mono_font_size: f32,
    /// The families the interface and the fixed-pitch surfaces are set in —
    /// see [`crate::model::fonts`].
    pub fonts: fonts::Families,
    /// The hue the greys carry, and how much of it.
    pub tint: Tint,
    /// How wide a page that has not been set either way is drawn — see
    /// [`crate::model::settings::Appearance::wide_pages`].
    pub wide_pages: bool,
    /// How a new board is laid out — see
    /// [`crate::model::settings::Appearance::board_view`].
    pub board_view: artifact::board::View,
    pub indent_project_rows: bool,
    /// Whether a long line in a code block wraps rather than scrolling — see
    /// [`apply_wrap_code`].
    pub wrap_code: bool,
    /// Whether the window is showing the frame meter. Runtime only — a switch
    /// you left on is not a preference worth restoring.
    pub meter: bool,
    /// The registry's mark for each configured agent, by name. Empty until the
    /// catalog lands; filled in by retries after an offline launch.
    agent_icons: HashMap<String, Icon>,
    /// Bumped by every [`Self::load_agent_icons`]; a retry loop holding an
    /// older value stops.
    icon_pass: u64,
    /// The registry's mark for each agent another machine's identities run
    /// on, by registry id, and the ids asked for.
    registry_icons: HashMap<String, Icon>,
    registry_asked: HashSet<String>,
    /// What each project was last showing — where a launch puts you back.
    last: BTreeMap<ProjectId, state::Entry>,
    /// The hand-arranged order of each project's entries. Empty for a project
    /// nobody has dragged a row in, which lists by stamp until they do — see
    /// [`order`].
    pub(super) order: BTreeMap<ProjectId, Vec<state::Entry>>,
    /// The entries pinned to the top of each project's list — see [`order`].
    pub(super) pinned: BTreeMap<ProjectId, Vec<state::Entry>>,
    /// What each project's list is ordered by under its pins — see [`order`],
    /// which [`state::Sort::Manual`] reads and the other two leave alone.
    pub(super) sort: BTreeMap<ProjectId, state::Sort>,
    /// The main window's last frame, carried so the whole-file rewrite in
    /// [`Self::save`] keeps it.
    window: Option<state::Frame>,
    /// The arrangements this machine holds. The window's rather than a
    /// project's: a space can hold panes from several — see [`spaces`]. Which
    /// one is shown is the strip's `front`.
    pub spaces: Vec<Space>,
    /// The agents and teams this machine and each connected one keep, as
    /// their runtimes last announced them.
    rosters: HashMap<Machine, Roster>,
    /// The window's tabs, and which is in front — see [`tabs`].
    strip: Vec<Slot>,
    front: Option<Slot>,
    /// The tab the next opening replaces — see [`Workspace::open_tab`].
    /// Runtime only.
    preview: Option<Member>,
    /// Spaces whose members the sidebar hides, by id.
    folded_spaces: std::collections::HashSet<String>,
    agent_order: Vec<String>,
    folded_teams: std::collections::HashSet<String>,
    /// Apps whose pages the sidebar hides, by their server's name.
    folded_apps: std::collections::HashSet<String>,
    /// Identities whose sessions the sidebar lists under them, by id.
    open_agents: std::collections::HashSet<String>,
    /// The order the sidebar lists each space's members in, by space id.
    space_order: std::collections::BTreeMap<String, Vec<Member>>,
    /// The sidebar's sections whose rows are hidden, by name.
    folded_sections: std::collections::HashSet<String>,
    /// The palette's commands last run, most recent first.
    recent_commands: Vec<String>,
    /// The `/` commands last sent to each agent — [`State::sent_commands`].
    sent_commands: std::collections::BTreeMap<String, Vec<String>>,
    /// The release whose What's New was last shown — [`State::release`].
    release: Option<crate::model::version::Version>,
    /// Where each canvas and design was last looked at — [`State::cameras`].
    /// Written with the rest of the state, not as it moves.
    cameras: BTreeMap<ProjectId, Vec<state::Camera>>,
    /// Terminal runs a machine asked for before the window held their
    /// session, each started once it does.
    parked_terminals: HashMap<SessionId, Option<protocol::agent::Interactive>>,
    /// The apps this machine's MCP servers offer and those loaded from a
    /// folder. None without a web view.
    pub served: Vec<crate::model::served::ServedApp>,
    /// What the configured agents' skills were last scanned as.
    pub skills: Entity<Skills>,
    /// The welcome project asked of the runtime and not opened yet.
    welcome: Option<ProjectId>,
    /// Notifies once typing in an article pauses.
    typed: Option<Task<()>>,
}

impl Workspace {
    pub fn new(settings: Settings, state: State, cx: &mut Context<Self>) -> Self {
        // The open projects' paths first, so each id's path is the one its
        // project is listed under.
        let mut ids = ProjectIds::default();
        for path in &state.projects {
            ids.intern(Machine::Local, path);
        }
        let welcome = state
            .welcome
            .as_deref()
            .map(|path| ids.intern(Machine::Local, path));
        let last = ids.intern_keys(state.last);
        let order = ids.intern_keys(state.order);
        let pinned = ids.intern_keys(state.pinned);
        let sort = ids.intern_keys(state.sort);
        let cameras = ids.intern_keys(state.cameras);
        let spaces = Self::in_order(
            <crate::model::spaces::Shelf as crate::model::spaces::Store>::all()
                .into_iter()
                .map(|space| space.map(&mut |path| ids.intern(Machine::Local, &path)))
                .collect(),
            &state.spaces,
        );
        let space_order = state
            .space_order
            .into_iter()
            .map(|(space, members)| {
                let members = members
                    .into_iter()
                    .map(|member| member.map(|path| ids.intern(Machine::Local, &path)))
                    .collect();
                (space, members)
            })
            .collect();
        let tabs: Option<Vec<Slot>> = state.tabs.map(|tabs| {
            tabs.into_iter()
                .map(|slot| slot.map(|path| ids.intern(Machine::Local, &path)))
                .collect()
        });
        let front = state
            .front
            .map(|slot| slot.map(|path| ids.intern(Machine::Local, &path)));
        let look = settings.appearance.clone();
        cx.set_scrollbar_visibility(look.scrollbars.into());
        cx.set_editor_text_size(editor::TextSize {
            step: 1.,
            min: settings::CONTENT_TEXT_SIZE.0,
            max: settings::CONTENT_TEXT_SIZE.1,
        });
        crate::model::typography::set_terminal_size(look.mono_font_size, cx);
        crate::model::typography::set_file_size(look.mono_font_size, cx);
        Host::install(Runtime::load(), cx);
        let mut this = Self {
            settings,
            projects: Vec::new(),
            active: None,
            appearance: look.mode,
            cursor_blink: look.cursor_blink,
            text_size: look.text_size,
            article_font_size: look.article_font_size,
            mono_font_size: look.mono_font_size,
            fonts: fonts::Families::of(&look),
            tint: Tint::new(look.hue, look.chroma),
            wide_pages: look.wide_pages,
            board_view: look.board_view,
            indent_project_rows: look.indent_project_rows,
            wrap_code: look.wrap_code,
            meter: false,
            ids,
            agent_icons: HashMap::new(),
            icon_pass: 0,
            registry_icons: HashMap::new(),
            registry_asked: HashSet::new(),
            last,
            order,
            pinned,
            sort,
            window: state.window,
            spaces,
            rosters: HashMap::from([(Machine::Local, Host::local(cx, |runtime| runtime.roster()))]),
            strip: Vec::new(),
            front: None,
            preview: None,
            folded_spaces: state.folded_spaces.iter().cloned().collect(),
            agent_order: state.agent_order,
            folded_teams: state.folded_teams.into_iter().collect(),
            folded_apps: state.folded_apps.into_iter().collect(),
            open_agents: state.open_agents.into_iter().collect(),
            space_order,
            folded_sections: state.folded_sections.iter().cloned().collect(),
            recent_commands: state.commands,
            sent_commands: state.sent_commands,
            release: state.release,
            cameras,
            parked_terminals: HashMap::new(),
            served: Vec::new(),
            skills: cx.new(|_| Skills::default()),
            welcome,
            typed: None,
        };
        let served = Host::local(cx, |runtime| runtime.apps());
        this.serve_apps(served, cx);
        this.reopen(state.welcome, state.projects, cx);
        for project in &mut this.projects {
            project.expanded = !state.collapsed.contains(&project.path);
        }
        this.active = (!this.projects.is_empty()).then_some(state.active);
        this.open_last_entry(cx);
        this.restore_tabs(tabs, front, state.space, cx);
        this.bring_up_tabs(cx);
        this.bring_up_space(cx);
        this.load_agent_icons(cx);
        cx.set_global(this.settings.browser.clone());
        this.follow_runtime(cx);
        // Temporary dev hook: `CYDONIA_TEST_PROMPT` sends a prompt on launch
        // so a turn can be verified without a composer. Here rather than on
        // connect, which a resume would fire again.
        if let Ok(prompt) = std::env::var("CYDONIA_TEST_PROMPT") {
            let id = match (this.active_id(), this.settings.agents.first().cloned()) {
                (Some(id), _) => Task::ready(Some(id)),
                (None, Some(entry)) => this.new_session(entry, None, cx),
                (None, None) => Task::ready(None),
            };
            id.answered(&mut this, cx, |this, id, cx| {
                if let Some(id) = id {
                    this.send(id, prompt, cx);
                }
            })
            .detach();
        }
        this
    }

    pub(crate) fn save(&self) {
        state::save(&State {
            projects: self.paths(),
            active: self
                .active
                .map(|ix| {
                    self.projects[..ix]
                        .iter()
                        .filter(|open| self.ids.kept(open.id).is_some())
                        .count()
                })
                .unwrap_or_default(),
            collapsed: self
                .projects
                .iter()
                .filter(|project| !project.expanded)
                .filter_map(|project| Some(self.ids.kept(project.id)?.to_path_buf()))
                .collect(),
            last: self.ids.path_keys(&self.last),
            order: self.ids.path_keys(&self.order),
            pinned: self.ids.path_keys(&self.pinned),
            sort: self.ids.path_keys(&self.sort),
            space: self.active_space().map(|space| space.id.clone()),
            spaces: self.space_tabs().map(str::to_owned).collect(),
            folded_spaces: self
                .spaces
                .iter()
                .filter(|space| self.folded_spaces.contains(&space.id))
                .map(|space| space.id.clone())
                .collect(),
            agent_order: self.agent_order.clone(),
            folded_teams: self
                .teams()
                .iter()
                .filter(|team| self.folded_teams.contains(&team.id))
                .map(|team| team.id.clone())
                .collect(),
            folded_apps: self
                .served
                .iter()
                .filter(|app| self.folded_apps.contains(&app.server))
                .map(|app| app.server.clone())
                .collect(),
            open_agents: self
                .roster(Machine::Local)
                .identities
                .iter()
                .filter(|identity| self.open_agents.contains(&identity.id))
                .map(|identity| identity.id.clone())
                .collect(),
            space_order: self
                .space_order
                .iter()
                .filter(|(id, _)| self.spaces.iter().any(|space| &space.id == *id))
                .map(|(id, order)| {
                    let order = order
                        .iter()
                        .filter(|member| self.keeps(member))
                        .map(|member| member.clone().map(|id| self.path_of(id).to_path_buf()))
                        .collect();
                    (id.clone(), order)
                })
                .collect(),
            folded_sections: {
                let mut folded: Vec<String> = self.folded_sections.iter().cloned().collect();
                folded.sort();
                folded
            },
            window: self.window,
            commands: self.recent_commands.clone(),
            sent_commands: self.sent_commands.clone(),
            release: self.release.clone(),
            tabs: Some(
                self.strip
                    .iter()
                    .filter(|slot| slot.entry().is_none_or(|member| self.keeps(member)))
                    .map(|slot| slot.clone().map(|id| self.path_of(id).to_path_buf()))
                    .collect(),
            ),
            front: self
                .front_slot()
                .filter(|slot| slot.entry().is_none_or(|member| self.keeps(member)))
                .map(|slot| slot.clone().map(|id| self.path_of(id).to_path_buf())),
            cameras: self.ids.path_keys(&self.cameras),
            welcome: None,
        });
    }

    /// Whether `notes`, a release's What's New, are newer than any shown.
    pub fn release_unseen(&self, notes: &crate::model::version::Version) -> bool {
        self.release
            .as_ref()
            .is_none_or(|seen| notes.newer_than(seen))
    }

    /// Record `notes` as shown.
    pub fn saw_release(&mut self, notes: crate::model::version::Version) {
        if self.release_unseen(&notes) {
            self.release = Some(notes);
            self.save();
        }
    }

    /// The palette's commands last run, most recent first.
    pub fn recent_commands(&self) -> &[String] {
        &self.recent_commands
    }

    /// Put a command run from the palette at the head of the recent ones.
    pub fn ran_command(&mut self, key: String) {
        self.recent_commands.retain(|held| *held != key);
        self.recent_commands.insert(0, key);
        self.recent_commands.truncate(RECENT_COMMANDS);
        self.save();
    }

    /// The `/` commands last sent to the agent named `agent`, most recent
    /// first.
    pub fn sent_commands(&self, agent: &str) -> &[String] {
        self.sent_commands
            .get(agent)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Put `command` at the head of the ones last sent to `agent`.
    pub fn sent_command(&mut self, agent: String, command: String) {
        let sent = self.sent_commands.entry(agent).or_default();
        sent.retain(|held| *held != command);
        sent.insert(0, command);
        sent.truncate(SENT_COMMANDS);
        self.save();
    }

    /// Where `entry` was last looked at.
    pub fn camera(&self, entry: &Entry) -> Option<Camera> {
        self.cameras
            .get(&entry.project)?
            .iter()
            .find(|held| held.kind == entry.kind && held.id == entry.id)
            .map(|held| Camera {
                center: (held.x, held.y),
                zoom: held.zoom,
            })
    }

    /// Note where `entry` is looked at, for the next [`Self::save`].
    pub fn set_camera(&mut self, entry: &Entry, camera: Camera) {
        let held = self.cameras.entry(entry.project).or_default();
        held.retain(|held| held.kind != entry.kind || held.id != entry.id);
        held.push(state::Camera {
            kind: entry.kind,
            id: entry.id.clone(),
            x: camera.center.0,
            y: camera.center.1,
            zoom: camera.zoom,
        });
    }

    /// Write down where the main window stands, if it has moved.
    pub fn set_window(&mut self, frame: state::Frame) {
        if self.window != Some(frame) {
            self.window = Some(frame);
            self.save();
        }
    }

    /// The other half of [`Self::save`]: the preferences, into the file a
    /// person edits. Split because the two move on different clocks — opening
    /// a project rewrites the bookkeeping and must not touch `settings.toml`,
    /// where somebody's comments live.
    fn save_appearance(&self) {
        let _ = settings::set_appearance(&settings::Appearance {
            mode: self.appearance,
            cursor_blink: self.cursor_blink,
            text_size: self.text_size,
            article_font_size: self.article_font_size,
            mono_font_size: self.mono_font_size,
            ui_font: self.fonts.sans.as_ref().map(ToString::to_string),
            article_font: self.fonts.body.as_ref().map(ToString::to_string),
            mono_font: self.fonts.mono.as_ref().map(ToString::to_string),
            theme: self.settings.appearance.theme.clone(),
            hue: self.tint.hue,
            vibrancy: self.settings.appearance.vibrancy,
            blur: self.settings.appearance.blur,
            chroma: self.tint.chroma,
            wide_pages: self.wide_pages,
            outline: self.settings.appearance.outline,
            comments: self.settings.appearance.comments,
            board_view: self.board_view,
            indent_project_rows: self.indent_project_rows,
            extended_sidebar: self.settings.appearance.extended_sidebar,
            spaces_in_sidebar: self.settings.appearance.spaces_in_sidebar,
            floating: self.settings.appearance.floating,
            content_opacity: self.settings.appearance.content_opacity,
            settings_sidebar_fits: self.settings.appearance.settings_sidebar_fits,
            traffic_lights: self.settings.appearance.traffic_lights,
            scrollbars: self.settings.appearance.scrollbars,
            sidebar_scrollbars: self.settings.appearance.sidebar_scrollbars,
            wrap_code: self.wrap_code,
            highlight: self.settings.appearance.highlight,
            accent: self.settings.appearance.accent,
            selection: self.settings.appearance.selection,
            search: self.settings.appearance.search,
            comment_color: self.settings.appearance.comment_color,
            caret: self.settings.appearance.caret,
            caret_shape: self.settings.appearance.caret_shape,
            caret_height: self.settings.appearance.caret_height,
            hollow_caret: self.settings.appearance.hollow_caret,
            terminal_caret: self.settings.appearance.terminal_caret,
        });
    }

    // ── agents ───────────────────────────────────────────────────────

    /// Keep each configured agent's icon, as the installed
    /// [`agent::IconLoader`] gives them. Off the UI thread — the registry is a
    /// blocking fetch on a cold cache — and a failure just leaves the map
    /// empty.
    fn load_agent_icons(&mut self, cx: &mut Context<Self>) {
        let Some(&agent::IconLoader {
            configured: load, ..
        }) = cx.try_global::<agent::IconLoader>()
        else {
            return;
        };
        let configured = self.settings.agents.clone();
        let pass = {
            self.icon_pass += 1;
            self.icon_pass
        };
        // Retried with backoff while any configured agent is without a mark.
        // An entry the registry does not publish never gets one, so the
        // retries are capped rather than run until every entry has one.
        cx.spawn(async move |this, cx| {
            let mut delay = ICON_RETRY_FIRST;
            for attempt in 0..=ICON_RETRIES {
                if attempt > 0 {
                    cx.background_executor().timer(delay).await;
                    delay *= 2;
                }
                let held = configured.clone();
                let icons = cx
                    .background_executor()
                    .spawn(async move { load(&held) })
                    .await;
                let complete = icons.len() == configured.len();
                let current = this
                    .update(cx, |workspace, cx| {
                        if workspace.icon_pass != pass {
                            return false;
                        }
                        // Merged: a pass that failed where an earlier one did
                        // not must not take a mark back off the screen.
                        workspace.agent_icons.extend(icons);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !current || complete {
                    return;
                }
            }
        })
        .detach();
    }

    /// Load the registry's mark for each agent the connected machines'
    /// identities run on not asked for yet, off the UI thread.
    pub(crate) fn load_registry_icons(&mut self, cx: &mut Context<Self>) {
        let Some(&agent::IconLoader { registry: load, .. }) = cx.try_global::<agent::IconLoader>()
        else {
            return;
        };
        let ids: Vec<String> = self
            .rosters
            .iter()
            .filter(|(machine, _)| **machine != Machine::Local)
            .flat_map(|(_, roster)| &roster.identities)
            .filter(|identity| self.registry_asked.insert(identity.acp.clone()))
            .map(|identity| identity.acp.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let icons = cx
                .background_executor()
                .spawn(async move { load(&ids) })
                .await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.registry_icons.extend(icons);
                cx.notify();
            });
        })
        .detach();
    }

    /// The registry's mark for the agent another machine's identity names
    /// as `acp`, once loaded.
    pub fn registry_icon(&self, acp: &str) -> Option<Icon> {
        self.registry_icons.get(acp).cloned()
    }

    /// The registry's mark for whatever this session runs on.
    pub fn agent_icon(&self, name: &str) -> Option<Icon> {
        self.agent_icons.get(name).cloned()
    }

    /// Scan the skills of every configured agent that reads them, over every
    /// open project.
    pub fn scan_skills(&self, cx: &mut App) {
        let harnesses = Harness::ALL
            .into_iter()
            .filter(|harness| self.harness_agent(*harness).is_some())
            .collect();
        let projects = self.projects.iter().map(|open| open.path.clone()).collect();
        self.skills
            .update(cx, |skills, cx| skills.scan(harnesses, projects, cx));
    }

    /// The name of the first configured agent running with `harness`'s skills.
    pub fn harness_agent(&self, harness: Harness) -> Option<&str> {
        self.settings
            .agents
            .iter()
            .find(|agent| agent.program().map(Harness::from) == Some(harness))
            .map(|agent| agent.name.as_str())
    }

    /// Which agent an unasked-for session runs on: whoever the project is
    /// already talking to, else the first one configured.
    ///
    /// Read out of `settings.toml` in both cases, never off the session. A
    /// session keeps its own copy of the entry it was opened on and the file
    /// moves under it — an agent uninstalled leaves a session pointing at a
    /// command that is gone, and handing that back opens a second session
    /// that cannot start either.
    pub fn preferred_agent(&self, cx: &App) -> Option<Agent> {
        self.active_session(cx)
            .and_then(|chat| self.agent_for(&chat.entry))
            .or_else(|| self.settings.agents.first())
            .cloned()
    }

    /// The entry `settings.toml` files for the agent this one is a copy of —
    /// see [`Agent::named`].
    pub(super) fn agent_for(&self, held: &Agent) -> Option<&Agent> {
        Agent::named(&self.settings.agents, held.id.as_deref(), &held.name)
    }

    /// Under a test: `agents` written to `settings.toml`, where the runtime
    /// reads them, and held as the file's.
    #[cfg(test)]
    pub(crate) fn install_agents(&mut self, agents: Vec<Agent>, cx: &mut Context<Self>) {
        #[derive(serde::Serialize)]
        struct Listed<'a> {
            agents: &'a [Agent],
        }
        let path = runtime::settings::path().unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let listed = toml::to_string(&Listed { agents: &agents }).unwrap();
        std::fs::write(path, listed).unwrap();
        self.settings.agents = agents;
        Host::local(cx, Runtime::reload_agents);
        self.take_events(cx);
    }

    /// Re-read `settings.toml`. Installing an agent writes that file, and
    /// reading it back is what keeps this list identical to it — cheaper than
    /// a second copy of the rule for which entry an install replaces.
    pub fn reload_settings(&mut self, cx: &mut Context<Self>) {
        if let Ok(settings) = settings::load() {
            self.settings = settings;
            cx.set_global(self.settings.browser.clone());
            Host::local(cx, Runtime::reload_agents);
            self.take_events(cx);
            self.readopt_agents(cx);
            self.load_agent_icons(cx);
        }
        cx.notify();
    }

    /// Hand every session the file's copy of the agent it names — see
    /// [`readopt`], which is the rule for one of them.
    fn readopt_agents(&self, cx: &mut App) {
        let agents = &self.settings.agents;
        for project in self
            .projects
            .iter()
            .filter(|project| project.machine == Machine::Local)
        {
            for held in &project.sessions {
                let mut entry = held.chat.read(cx).entry.clone();
                readopt(agents, &mut entry);
                Host::call(
                    cx,
                    Machine::Local,
                    protocol::sessions::Request::set_entry {
                        session: held.id.id,
                        entry,
                    },
                )
                .detach();
            }
        }
    }

    /// Paint `appearance` in a bundled theme family, or bezel's own palette
    /// for `None`.
    pub fn set_theme(
        &mut self,
        appearance: bezel::theme::Appearance,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.settings.appearance.theme.set(appearance, name);
        self.apply_palette(cx);
        self.save_appearance();
        cx.notify();
    }

    /// The family `appearance` is painted in, if it names one with a variant
    /// for it.
    pub fn theme(
        &self,
        appearance: bezel::theme::Appearance,
    ) -> Option<&'static bezel::theme::ThemeFamily> {
        self.settings
            .appearance
            .theme
            .get(appearance)
            .and_then(crate::model::themes::named)
            .filter(|family| family.variant(appearance).is_some())
    }

    /// Rebuild the palette from the appearance settings and the families.
    fn apply_palette(&self, cx: &mut App) {
        crate::model::palette::apply(
            crate::model::palette::Inputs::of(&self.settings.appearance, self.fonts.clone()),
            cx,
        );
    }

    /// The settings window's choice. bezel repaints on `set_mode`;
    /// `settings.toml` is what makes it survive a relaunch.
    pub fn set_appearance(&mut self, mode: AppearanceMode, cx: &mut Context<Self>) {
        self.appearance = mode;
        cx.set_appearance_mode(mode);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_vibrancy(&mut self, alpha: f32, cx: &mut Context<Self>) {
        let (min, max) = settings::VIBRANCY;
        self.settings.appearance.vibrancy = alpha.clamp(min, max);
        self.apply_transparency(cx);
    }

    pub fn set_blur(&mut self, radius: f32, cx: &mut Context<Self>) {
        let (min, max) = settings::BLUR;
        self.settings.appearance.blur = radius.clamp(min, max);
        self.apply_transparency(cx);
    }

    pub fn set_content_opacity(&mut self, opacity: f32, cx: &mut Context<Self>) {
        let (min, max) = settings::CONTENT_OPACITY;
        self.settings.appearance.content_opacity = opacity.clamp(min, max);
        self.apply_transparency(cx);
    }

    fn apply_transparency(&mut self, cx: &mut Context<Self>) {
        apply_transparency(&self.settings.appearance, cx);
        self.save_appearance();
        cx.notify();
    }

    /// Show a surface, or stop showing it. Written through to `settings.toml`
    /// rather than app state: it is the file the gate is read back from.
    /// A failed write leaves both halves alone, so the switch stays where it
    /// was rather than claiming a gate the file does not carry.
    ///
    /// Nothing is reloaded either way. What a project holds is read when it
    /// opens and the gate is applied at the accessors below, so switching one
    /// on shows what was already there rather than needing a rescan.
    pub fn set_feature(&mut self, feature: Feature, on: bool, cx: &mut Context<Self>) {
        if settings::set_feature(feature, on).is_err() {
            return;
        }
        feature.set(&mut self.settings.features, on);
        Host::local(cx, Runtime::reload_mcp);
        cx.notify();
    }

    /// Move a command's chord, or take it back to its default.
    ///
    /// The file and this copy only. Putting the keymap back together is the
    /// caller's — see [`crate::view::keymap::rebind`], which the settings
    /// window runs once the write has landed: a model that reached into the
    /// keymap would be a model that knows what the app's actions are.
    pub fn set_shortcut(&mut self, key: &str, chord: Option<&str>, cx: &mut Context<Self>) {
        if settings::set_shortcut(key, chord).is_err() {
            return;
        }
        self.settings.shortcuts.set(key, chord);
        cx.notify();
    }

    pub fn set_emacs_shortcuts(&mut self, on: bool, cx: &mut Context<Self>) {
        if settings::set_emacs_shortcuts(on).is_err() {
            return;
        }
        self.settings.shortcuts.emacs = on;
        cx.notify();
    }

    // ── the tool server ──────────────────────────────────────────

    /// MCP's settings, as the runtime serves the tools under them.
    pub fn mcp(&self, cx: &App) -> Mcp {
        cx.global::<Host>().runtime.mcp()
    }

    /// Change MCP's settings in the runtime, which writes them to
    /// `settings.toml` and serves the tools under them. A failed write
    /// changes nothing.
    fn set_mcp(&mut self, change: impl FnOnce(&mut Mcp), cx: &mut Context<Self>) {
        let set = Host::local(cx, |runtime| {
            let mut mcp = runtime.mcp();
            change(&mut mcp);
            runtime.set_mcp(mcp)
        });
        if set.is_ok() {
            cx.notify();
        }
    }

    pub fn set_mcp_serve(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_mcp(|mcp| mcp.serve = on, cx);
    }

    /// Offer the tools that change a project, or withhold them.
    pub fn set_mcp_write(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_mcp(|mcp| mcp.write = on, cx);
    }

    /// Offer the tools that delete an entry, or withhold them.
    pub fn set_mcp_delete(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_mcp(|mcp| mcp.delete = on, cx);
    }

    // ── browser ──────────────────────────────────────────────────

    /// What a new browser tab opens on.
    pub fn set_browser_home(&mut self, home: String, cx: &mut Context<Self>) {
        if self.settings.browser.set_home(home).is_err() {
            return;
        }
        cx.set_global(self.settings.browser.clone());
        cx.notify();
    }

    /// Offer agents the browser tools that read pages, or withhold them.
    pub fn set_browser_agents_read(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_mcp(|mcp| mcp.browser_read = on, cx);
    }

    /// Offer agents the browser tools that click and type, or withhold them.
    pub fn set_browser_agents_act(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_mcp(|mcp| mcp.browser_act = on, cx);
    }

    /// The hosts agents may not read or act on.
    pub fn set_browser_agents_blocked(&mut self, hosts: Vec<String>, cx: &mut Context<Self>) {
        if self.settings.browser.set_agents_blocked(hosts).is_err() {
            return;
        }
        cx.set_global(self.settings.browser.clone());
        cx.notify();
    }

    /// Whether pages built from now on keep what they store across restarts.
    pub fn set_browser_keep_signed_in(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.browser.set_keep_signed_in(on).is_err() {
            return;
        }
        cx.set_global(self.settings.browser.clone());
        cx.notify();
    }

    /// Where the address field's searches go, as a `%s` template.
    pub fn set_browser_search(&mut self, search: String, cx: &mut Context<Self>) {
        if self.settings.browser.set_search(search).is_err() {
            return;
        }
        cx.set_global(self.settings.browser.clone());
        cx.notify();
    }

    /// Where the tools answer, while they do.
    pub fn mcp_url(&self) -> Option<String> {
        runtime::agent::serve::url()
    }

    // ── releases ─────────────────────────────────────────────────

    /// Whether a finished turn is worth telling the system about. Written
    /// through to `settings.toml` first, as every switch here is.
    pub fn set_notify_turns(&mut self, on: bool, cx: &mut Context<Self>) {
        if settings::set_notify_turns(on).is_err() {
            return;
        }
        self.settings.notify_turns = on;
        cx.notify();
    }

    pub fn set_drawer_composer(&mut self, on: bool, cx: &mut Context<Self>) {
        if settings::set_drawer_composer(on).is_err() {
            return;
        }
        self.settings.drawer_composer = on;
        cx.notify();
    }

    pub fn set_download_web_images(&mut self, on: bool, cx: &mut Context<Self>) {
        if settings::set_download_web_images(on).is_err() {
            return;
        }
        self.settings.download_web_images = on;
        crate::model::media::set_pasting(self.settings.pasting(), cx);
        cx.notify();
    }

    pub fn set_paste_images_in_source(&mut self, on: bool, cx: &mut Context<Self>) {
        if settings::set_paste_images_in_source(on).is_err() {
            return;
        }
        self.settings.paste_images_in_source = on;
        crate::model::media::set_pasting(self.settings.pasting(), cx);
        cx.notify();
    }

    /// Look for releases on our own, or stop looking. Written to the file the
    /// next launch reads and told to the running updater. A release already
    /// staged is left alone.
    pub fn set_auto_update(&mut self, on: bool, cx: &mut Context<Self>) {
        if settings::set_auto_update(on).is_err() {
            return;
        }
        self.settings.auto_update = on;
        if let Some(updater) = update::of(cx) {
            updater.update(cx, |updater, cx| updater.set_auto(on, cx));
        }
        cx.notify();
    }

    /// Move the watch's bounce. Written through to `settings.toml` first, for
    /// the reason [`Self::set_feature`] is, and clamped on the way in.
    ///
    /// Nothing is re-armed: every watch reads the interval on each pass.
    pub fn set_watch_bounce(&mut self, ms: u64, cx: &mut Context<Self>) {
        let ms = ms.clamp(watch::BOUNCE_RANGE.0, watch::BOUNCE_RANGE.1);
        if settings::set_watch_bounce(ms).is_err() {
            return;
        }
        self.settings.watch_bounce = ms;
        Host::local(cx, |runtime| runtime.set_watch_bounce(ms));
        cx.notify();
    }

    /// The caret is bezel's, so the setting is: nothing here reads it back.
    pub fn set_cursor_blink(&mut self, blink: bool, cx: &mut Context<Self>) {
        self.cursor_blink = blink;
        cx.set_caret_blink(blink);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_traffic_lights(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.appearance.traffic_lights = on;
        apply_caption_style(on, cx);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_floating(&mut self, floating: bool, cx: &mut Context<Self>) {
        self.settings.appearance.floating = floating;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_extended_sidebar(&mut self, extended: bool, cx: &mut Context<Self>) {
        self.settings.appearance.extended_sidebar = extended;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_spaces_in_sidebar(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.appearance.spaces_in_sidebar = on;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_settings_sidebar_fits(&mut self, fits: bool, cx: &mut Context<Self>) {
        self.settings.appearance.settings_sidebar_fits = fits;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_caret_shape(&mut self, shape: settings::CaretShape, cx: &mut Context<Self>) {
        self.settings.appearance.caret_shape = shape;
        cx.set_caret_shape(shape.into());
        self.save_appearance();
        cx.notify();
    }

    pub fn set_terminal_caret(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.appearance.terminal_caret = on;
        fonts::set_terminal_caret(on);
        self.apply_palette(cx);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_caret_height(&mut self, height: settings::CaretHeight, cx: &mut Context<Self>) {
        self.settings.appearance.caret_height = height;
        cx.set_caret_height(height.into());
        self.save_appearance();
        cx.notify();
    }

    pub fn set_hollow_caret(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.appearance.hollow_caret = on;
        cx.set_inactive_caret(settings::inactive_caret(on));
        self.save_appearance();
        cx.notify();
    }

    pub fn set_text_size(&mut self, points: f32, cx: &mut Context<Self>) {
        self.text_size = points;
        cx.set_base_text_size(points);
        self.save_appearance();
        cx.notify();
    }

    pub fn article_font_size(&self) -> f32 {
        self.article_font_size.unwrap_or(self.text_size)
    }

    pub fn set_article_font_size(&mut self, points: f32, cx: &mut Context<Self>) {
        self.article_font_size = Some(settings::clamp_content_text_size(points));
        self.save_appearance();
        cx.notify();
    }

    /// The size every fixed-pitch surface starts at. Both are rebased: one
    /// saved size, and the zoom each of them carries is unwound against it.
    pub fn set_mono_font_size(&mut self, points: f32, cx: &mut Context<Self>) {
        self.mono_font_size = settings::clamp_content_text_size(points);
        crate::model::typography::set_terminal_size(self.mono_font_size, cx);
        crate::model::typography::set_file_size(self.mono_font_size, cx);
        self.save_appearance();
        cx.notify();
    }

    /// Set the interface family, the fixed-pitch one, or both. `None` in a
    /// slot is the palette's own face for it.
    pub fn set_fonts(&mut self, fonts: fonts::Families, cx: &mut Context<Self>) {
        self.fonts = fonts;
        self.apply_palette(cx);
        self.save_appearance();
        cx.notify();
    }

    /// How wide a page with nothing of its own to say is set. Every open
    /// article redraws: the ones carrying a width of their own keep it, and
    /// the rest follow this.
    pub fn set_wide_pages(&mut self, wide: bool, cx: &mut Context<Self>) {
        self.wide_pages = wide;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_comments(&mut self, comments: settings::CommentDisplay, cx: &mut Context<Self>) {
        self.settings.appearance.comments = comments;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_outline(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.appearance.outline = on;
        self.save_appearance();
        cx.notify();
    }

    /// How the next board made will be laid out. Nothing on screen moves: a
    /// board already made carries its own answer.
    pub fn set_default_board_view(&mut self, view: artifact::board::View, cx: &mut Context<Self>) {
        self.board_view = view;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_scrollbars(
        &mut self,
        value: settings::Scrollbars,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) {
        let look = &mut self.settings.appearance;
        if sidebar {
            look.sidebar_scrollbars = value;
        } else {
            look.scrollbars = value;
        }
        cx.set_scrollbar_visibility(look.scrollbars.into());
        self.save_appearance();
        cx.refresh_windows();
        cx.notify();
    }

    pub fn set_indent_project_rows(&mut self, indent: bool, cx: &mut Context<Self>) {
        self.indent_project_rows = indent;
        self.save_appearance();
        cx.notify();
    }

    pub fn set_highlight(&mut self, value: settings::Paint, cx: &mut Context<Self>) {
        self.settings.appearance.highlight = value;
        crate::model::palette::Washes::of(&self.settings.appearance).install();
        self.save_appearance();
        cx.refresh_windows();
        cx.notify();
    }

    pub fn set_selection(&mut self, value: Option<settings::Paint>, cx: &mut Context<Self>) {
        self.settings.appearance.selection = value;
        self.apply_palette(cx);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_caret(&mut self, value: Option<settings::Paint>, cx: &mut Context<Self>) {
        self.settings.appearance.caret = value;
        self.apply_palette(cx);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_search(&mut self, value: Option<settings::Paint>, cx: &mut Context<Self>) {
        self.settings.appearance.search = value;
        crate::model::palette::Washes::of(&self.settings.appearance).install();
        self.save_appearance();
        cx.refresh_windows();
        cx.notify();
    }

    pub fn set_comment_color(&mut self, value: Option<settings::Paint>, cx: &mut Context<Self>) {
        self.settings.appearance.comment_color = value;
        crate::model::palette::Washes::of(&self.settings.appearance).install();
        self.save_appearance();
        cx.refresh_windows();
        cx.notify();
    }

    pub fn set_wrap_code(&mut self, wrap: bool, cx: &mut Context<Self>) {
        self.wrap_code = wrap;
        apply_wrap_code(wrap, cx);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_accent(&mut self, accent: settings::Paint, cx: &mut Context<Self>) {
        self.settings.appearance.accent = accent;
        apply_accent(accent, cx);
        self.save_appearance();
        cx.notify();
    }

    pub fn set_tint(&mut self, tint: Tint, cx: &mut Context<Self>) {
        self.tint = tint;
        apply_tint(tint, cx);
        self.save_appearance();
        cx.notify();
    }

    // ── performance ──────────────────────────────────────────────────

    /// What this process is holding, counted off the state itself rather than
    /// tracked alongside it — a tally kept in parallel is a tally that can
    /// disagree with what is actually resident.
    pub fn resident(&self, cx: &App) -> Resident {
        let articles = || self.projects.iter().flat_map(|project| &project.articles);
        let sessions = || self.chats(cx).filter(|chat| chat.history_loaded());
        Resident {
            projects: self.projects.len(),
            articles: articles().count(),
            documents: articles()
                .filter(|article| article.document.is_some())
                .count(),
            sessions: sessions().count(),
            items: sessions().map(|chat| chat.items.len()).sum(),
        }
    }
}

impl EventEmitter<Reloaded> for Workspace {}

impl EventEmitter<ExportFailed> for Workspace {}

impl EventEmitter<BoardRefused> for Workspace {}

/// Point one session's entry at the file's copy of the agent it names.
///
/// A session carries its own copy, taken when it was opened, and one restored
/// while its agent was not on the machine carries the placeholder the runtime
/// leaves in its place — a name and no command, which is not
/// [`ChatSession::resumable`]. Installing that agent writes the entry the
/// placeholder stood in for, so re-reading the file without this leaves the
/// session reading as stranded with the agent sitting right there in
/// Settings › Agents.
///
/// A session whose agent the file still does not name keeps what it has. That
/// is the one nothing here can help, and it is what the notice is for.
pub fn readopt(agents: &[Agent], entry: &mut Agent) {
    if let Some(found) = Agent::named(agents, entry.id.as_deref(), &entry.name) {
        *entry = found.clone();
    }
}

/// Point bezel's tint at the preference. Free rather than a method because the
/// window reads its background appearance while it is being opened, which is
/// before there is a workspace to ask.
pub fn apply_tint(tint: Tint, cx: &mut App) {
    cx.set_brand(Brand { tint, ..cx.brand() });
}

/// Point bezel's accent at the preference.
pub fn apply_accent(accent: settings::Paint, cx: &mut App) {
    cx.set_brand(Brand {
        accent: accent.into(),
        ..cx.brand()
    });
}

/// How a fence breaks its lines, handed to the renderer that paints one.
///
/// Every document at once, the article's and the transcript's alike: one
/// answer is installed for the app, the way the highlighter and the type
/// ladder are. There is nowhere narrower to put it — a fence is painted by
/// `markdown::render`, which takes no per-surface layout.
pub fn apply_wrap_code(wrap: bool, cx: &mut App) {
    cx.set_markdown_layout(markdown::Layout { wrap_code: wrap });
}

/// How bezel draws the window buttons off macOS.
pub fn apply_caption_style(traffic_lights: bool, cx: &mut App) {
    use bezel::ui::{AppExt as _, titlebar::CaptionStyle};
    cx.set_caption_style(match traffic_lights {
        true => CaptionStyle::Lights,
        false => CaptionStyle::Rectangular,
    });
}

/// Hand the answer to bezel, which reapplies it on every light/dark switch
/// from then on — including the one the OS makes at sunset, which reaches
/// nothing of ours.
///
/// Never [`Vibrancy::On`]: bezel's light palette carries no translucent tokens.
/// Off macOS the window is always opaque.
pub fn apply_transparency(look: &settings::Appearance, cx: &mut App) {
    cx.set_brand(Brand {
        vibrancy_alpha: look.vibrancy,
        window_blur: look.blur,
        content_opacity: look.content_opacity,
        vibrancy: match cfg!(target_os = "macos") {
            true => Vibrancy::Auto,
            false => Vibrancy::Off,
        },
        ..cx.brand()
    });
}
