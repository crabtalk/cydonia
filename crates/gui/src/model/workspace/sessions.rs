//! The agent sessions running in a project, and what a turn does to one.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::{host::Host, project::HeldSession, terminal::Exited, workspace::Member};
use artifact::{kind::Kind, project::Project as _, session::mode::Mode};
use bezel::gpui::Entity;
use runtime::{
    agent::{Agent, serve},
    identity::launch::Interactive,
    preferences::{self as session_preferences, Choices, Offers},
    session::Connection,
    sessions::Opening,
};

/// One pick on an article's composer before its session exists, which is
/// kept as the article's agent's — see [`Workspace::article_identity`].
#[derive(Clone)]
pub enum AgentChoice {
    Mode(String),
    Config { id: String, value: String },
}

impl Workspace {
    /// Open a session in the active project. `seed` is its first prompt, sent
    /// as soon as the agent is up — what a card sent to a new session rides in on.
    ///
    /// The one place a session is born, so it is where the sessions switch
    /// bites: nothing spawns an agent until it has been turned on.
    pub fn new_session(
        &mut self,
        entry: Agent,
        seed: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let ix = self.active?;
        self.new_session_in(ix, entry, seed, true, cx)
    }

    /// The link to turns `from..=to` of a session, from 1, filing the session
    /// first so it has the number the link names.
    pub fn turn_link(&mut self, id: u64, from: usize, to: usize, cx: &mut App) -> Option<String> {
        self.mint_record(id, cx)?;
        self.session(id, cx)?.turn_link(from, to)
    }

    /// [`Self::new_session`] in the project at `ix` rather than the active one.
    /// `front` puts it in front of its project; without it, whatever the
    /// window shows stays put.
    pub fn new_session_in(
        &mut self,
        ix: usize,
        entry: Agent,
        seed: Option<String>,
        front: bool,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let cwd = self.projects.get(ix)?.path.clone();
        let preferences = session_preferences::load(&cwd, &entry, None);
        let opening = Opening {
            entry,
            cwd,
            mode: Mode::Gui,
            preferences,
            seed,
            identity: None,
            article: None,
        };
        self.start_session(ix, front, opening, None, cx)
    }

    /// Open `opening` in the project at `ix`. `front` puts it in front of its
    /// project. A terminal run is started as `terminal`, the identity it runs
    /// as.
    pub(super) fn start_session(
        &mut self,
        ix: usize,
        front: bool,
        opening: Opening,
        terminal: Option<&Identity>,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if !self.settings.features.sessions || ix >= self.projects.len() {
            return None;
        }
        let seed = opening.seed.clone();
        let opening = match opening.mode {
            Mode::Terminal => Opening {
                seed: None,
                ..opening
            },
            Mode::Gui => opening,
        };
        let id = Host::run(cx, |runtime| runtime.open(opening));
        let chat = Host::show(cx, id)?;
        if let Some(identity) = terminal {
            let launch = self.terminal_launch(id, identity, seed, cx);
            chat.update(cx, |chat, cx| chat.start_terminal(launch.as_ref(), cx));
            let failed = chat
                .read(cx)
                .terminal
                .as_ref()
                .is_some_and(|buffer| buffer.read(cx).state.failed());
            Host::run(cx, |runtime| runtime.terminal(id, failed));
        }
        if let Some(buffer) = chat.read(cx).terminal.clone() {
            cx.subscribe(&buffer, move |_, _, _: &Exited, cx| {
                let workspace = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        if let Some(member) = workspace.member_of_session(id, cx) {
                            workspace.drop_from_spaces(&member, cx);
                        }
                        workspace.close_session(id, cx);
                    });
                });
            })
            .detach();
        }
        self.follow_turns(&chat, cx);
        let project = &mut self.projects[ix];
        project.sessions.push(HeldSession { id, chat });
        if front {
            project.active = Some(id);
        }
        self.prune_archived_for(Some(Kind::Session), cx);
        cx.notify();
        Some(id)
    }

    /// What a terminal run as `identity` launches: its interactive command
    /// with the identity's choices, attached to our MCP server, `seed` as its
    /// first prompt.
    fn terminal_launch(
        &self,
        id: u64,
        identity: &Identity,
        seed: Option<String>,
        cx: &App,
    ) -> Option<Interactive> {
        let state = Host::session(cx, id)?;
        let offers = cx
            .global::<Host>()
            .runtime
            .offers
            .get(&state.cwd, &state.entry)
            .with(&identity.choices);
        let choices = match offers.config.is_empty() {
            true => identity.choices.clone(),
            false => Choices::capture(offers.modes.as_ref(), &offers.config),
        };
        let mut launch = Interactive::resolve(&state.entry, &choices, identity.terminal.as_ref())?;
        if let (Some(program), Some(url)) = (state.entry.program(), serve::url()) {
            launch.attach_mcp(program, &url, &state.cwd);
        }
        if let Some(seed) = seed.filter(|seed| !seed.is_empty()) {
            launch.prompt(state.entry.program(), seed);
        }
        Some(launch)
    }

    /// The member that names a session wherever it is open — what finds the
    /// tab holding it.
    pub fn member_of_session(&self, id: u64, cx: &App) -> Option<Member> {
        self.member_of(self.project_of(id)?, super::Showing::Session(id), cx)
    }

    /// Give a session the name that keeps, and write its file — what anything
    /// pointing at a session from outside the process needs.
    pub fn retain_session(&mut self, id: u64, cx: &mut Context<Self>) -> Option<String> {
        let record = Host::run(cx, |runtime| runtime.retain(id))?;
        cx.notify();
        Some(record)
    }

    /// Keep the session in front on disk, and remember it as its project's
    /// last entry.
    ///
    /// Called from [`Cydonia::save_panel_layout`], which is the only thing
    /// that runs often enough to catch a quit: nothing else writes a session's
    /// record between the one that opened it and the one that closes it.
    pub fn retain_active_session(&mut self, id: u64, cx: &mut Context<Self>) -> Option<String> {
        let ix = self.project_of(id)?;
        let record = self.retain_session(id, cx)?;
        self.note_landing(ix, Kind::Session, record.clone(), cx);
        cx.notify();
        Some(record)
    }

    pub fn fork_session(
        &mut self,
        source: u64,
        before: usize,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if !self.settings.features.sessions {
            return None;
        }
        let ix = self.project_of(source)?;
        self.mint_record(source, cx)?;
        let id = Host::run(cx, |runtime| runtime.fork(source, before))?;
        let fork = HeldSession::show(id, cx)?;
        self.follow_turns(&fork.chat, cx);
        self.projects[ix].sessions.push(fork);
        self.select_session(id, cx);
        Some(id)
    }

    /// See [`runtime::Runtime::rewind`].
    pub fn rewind_session(&mut self, id: u64, at: usize, cx: &mut Context<Self>) -> Option<String> {
        self.session_entity(id)?;
        Host::run(cx, |runtime| runtime.rewind(id, at))
    }

    pub fn set_draft(&mut self, id: u64, draft: String, cx: &mut Context<Self>) {
        if !self.load_history(id, cx) {
            return;
        }
        if self.session(id, cx).is_none_or(|chat| chat.draft == draft) {
            return;
        }
        // Coalesce typing into one write once it pauses.
        let save = cx.spawn(async move |workspace, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            let write = workspace
                .update(cx, |_, cx| Host::run(cx, |runtime| runtime.save_draft(id)))
                .ok()
                .flatten();
            if let Some(write) = write {
                cx.background_executor().spawn(async move { write() }).await;
            }
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.with_session(id, cx, |chat| chat.draft_save = None);
                workspace.prune_archived(cx);
            });
        });
        Host::run(cx, |runtime| runtime.set_draft(id, draft));
        self.with_session(id, cx, |chat| chat.draft_save = Some(save));
    }

    /// Every project's sessions are on show, so picking one brings its project
    /// forward with it.
    pub fn select_session(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(ix) = self.project_of(id) else {
            return;
        };
        if !self.load_history(id, cx) {
            return;
        }
        self.projects[ix].active = Some(id);
        self.active = Some(ix);
        // A session with no file yet is not somewhere to come back to.
        if let Some(record) = self.projects[ix]
            .session(id, cx)
            .and_then(|chat| chat.filed().map(str::to_owned))
        {
            self.note_landing(ix, Kind::Session, record, cx);
        }
        self.wake_session(id, cx);
        self.prune_archived_for(Some(Kind::Session), cx);
        cx.notify();
    }

    /// Point a session at an agent, if it has none and could have one.
    ///
    /// Called where a session is brought *forward* rather than where one is
    /// created: the session you are looking at is the one you are about to work
    /// in, and what an agent reports on connect — its modes, its model — is
    /// what the composer needs before the first prompt rather than after it.
    ///
    /// Only the one in front, or one a composer asks to reconnect. Every other
    /// session a project holds stays idle, which is what still keeps a launch
    /// from starting an agent per transcript. An archived one stays where it
    /// was put.
    pub(crate) fn wake_session(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.settings.features.sessions {
            return;
        }
        if self
            .session(id, cx)
            .is_some_and(|chat| chat.idle() && chat.resumable() && !chat.closed)
        {
            Host::run(cx, |runtime| runtime.resume(id));
        }
    }

    /// Where the open project holding session `id` is listed.
    pub fn project_of(&self, id: u64) -> Option<usize> {
        self.projects
            .iter()
            .position(|project| project.session_entity(id).is_some())
    }

    /// Read the project's filed sessions back, minting an id for each — ids
    /// mean nothing across a launch, so a reloaded one is as new as any. The
    /// agent is resolved by name; a session whose agent has since left
    /// `settings.toml` comes back readable but cannot reconnect.
    pub(super) fn restore_sessions(&mut self, ix: usize, cx: &mut Context<Self>) {
        let path = self.projects[ix].path.clone();
        let records = self.projects[ix].store().sessions();
        let _ = session_preferences::keep_sessions(&path, records.iter().map(|r| r.id.as_str()));
        for stored in records {
            self.restore_record(ix, stored, cx);
        }
    }

    /// Hold one filed session in the project at `ix`, idle.
    pub(super) fn restore_record(
        &mut self,
        ix: usize,
        stored: artifact::session::summary::Summary,
        cx: &mut Context<Self>,
    ) {
        let path = self.projects[ix].path.clone();
        let entry = super::named(
            &self.settings.agents,
            stored.agent_id.as_deref(),
            &stored.agent,
        )
        .cloned()
        // Nothing on this machine answers to it. The placeholder is a
        // name to show and no command to start, which is what
        // `Workspace::reachable` reads as stranded — and it keeps the
        // id, so the record is written back as findable as it arrived.
        .unwrap_or_else(|| Agent {
            name: stored.agent.clone(),
            id: stored.agent_id.clone(),
            command: String::new(),
            args: Vec::new(),
            env: Default::default(),
        });
        let identity = stored
            .identity
            .as_deref()
            .and_then(|id| self.identity(id))
            .map(|identity| (identity.id.clone(), identity.choices.clone()));
        // An archived session's transcript stays on disk until it is opened.
        let stored = match (!stored.closed)
            .then(|| self.projects[ix].store().session(&stored.id))
            .flatten()
        {
            Some(record) => Ok(record),
            None => Err(stored),
        };
        let identity = identity
            .as_ref()
            .map(|(id, choices)| (id.as_str(), choices));
        let Some(chat) = HeldSession::restore(path, entry, stored, identity, cx) else {
            return;
        };
        self.follow_turns(&chat.chat, cx);
        self.projects[ix].sessions.push(chat);
    }

    /// Send to a session, starting an agent for it when it has none — typing
    /// into a session read back from disk is what picks it up again.
    pub fn send(&mut self, id: u64, content: String, cx: &mut Context<Self>) {
        if !self.load_history(id, cx) {
            return;
        }
        // This is the second place an agent process starts, so it is the
        // second half of the gate.
        let enabled = self.settings.features.sessions;
        let record = Host::run(cx, |runtime| {
            let chat = runtime.session(id)?;
            // Said out loud rather than queued: with no agent to drain it, a
            // prompt pushed onto the queue reads as a message that went
            // nowhere.
            if !enabled && !chat.live() {
                runtime.notice(
                    id,
                    true,
                    "sessions are off — turn them on in Settings › Features",
                );
                return None;
            }
            // A message opening with a command the agent offers sends it.
            let command = content
                .strip_prefix('/')
                .and_then(|rest| rest.split_whitespace().next())
                .filter(|name| chat.commands.iter().any(|command| command.name == *name))
                .map(|name| (chat.entry.name.clone(), name.to_owned()));
            // Sending explicitly brings an archived conversation back into use.
            if chat.closed {
                runtime.unarchive(id);
            }
            if runtime
                .session(id)
                .is_some_and(|chat| chat.idle() && chat.resumable())
            {
                runtime.resume(id);
            }
            runtime.send(id, content);
            Some((runtime.session(id)?.filed().map(str::to_owned), command))
        });
        let Some((record, command)) = record else {
            return;
        };
        if let Some((agent, command)) = command {
            self.sent_command(agent, command);
        }
        if let Some(minted) = self.session(id, cx).and_then(|chat| chat.record.clone()) {
            self.keep_edited(Kind::Session, &minted);
        }
        if let (Some(record), Some(ix)) = (record, self.project_of(id)) {
            self.note_landing(ix, Kind::Session, record, cx);
        }
        cx.notify();
    }

    /// The session the article at `path` shows: the newest opened under it, or
    /// a new one on the preferred agent. Nothing while article threads are
    /// off.
    pub fn article_session(&mut self, path: &Path, cx: &mut Context<Self>) -> Option<u64> {
        self.article_thread(path, cx)
            .or_else(|| self.new_article_session(path, cx))
    }

    /// The newest session opened under the article at `path`, opening none.
    /// Nothing while article threads are off.
    pub fn article_thread(&self, path: &Path, cx: &App) -> Option<u64> {
        let (ix, article) = self.thread_article(path)?;
        self.projects[ix]
            .chats(cx)
            .filter(|chat| chat.article.as_deref() == Some(article.as_str()))
            .max_by_key(|chat| chat.touched())
            .map(|chat| chat.id)
    }

    /// Open another session under the article at `path`, as the article's
    /// agent — see [`Self::article_identity`]. The article shows it from then
    /// on — see [`Self::article_thread`].
    pub fn new_article_session(&mut self, path: &Path, cx: &mut Context<Self>) -> Option<u64> {
        let (ix, article) = self.thread_article(path)?;
        let identity = self.article_identity(path)?.clone();
        let entry = named(&self.settings.agents, Some(&identity.acp), &identity.acp)?.clone();
        let opening = Opening {
            entry,
            cwd: identity.workspace.clone(),
            mode: Mode::Gui,
            preferences: identity.choices.clone(),
            seed: None,
            identity: Some(identity.id.clone()),
            article: Some(article),
        };
        let id = Host::run(cx, |runtime| runtime.open(opening));
        let chat = HeldSession::show(id, cx)?;
        self.follow_turns(&chat.chat, cx);
        self.projects[ix].sessions.push(chat);
        cx.notify();
        Some(id)
    }

    /// The agent an article's session starts as: the first in
    /// [`Self::listed_identities`] whose workspace is the article's project.
    /// Nothing where no agent works there.
    pub fn article_identity(&self, path: &Path) -> Option<&Identity> {
        let (ix, _) = self.thread_article(path)?;
        let home = &self.projects[ix].path;
        self.listed_identities()
            .into_iter()
            .find(|identity| &identity.workspace == home)
    }

    /// What an article's session would start with before one is: its agent's
    /// program, and that program's offers in the article's project with the
    /// agent's choices on.
    pub fn article_offer(&self, path: &Path, cx: &App) -> Option<(Agent, Offers)> {
        let identity = self.article_identity(path)?;
        let entry = named(&self.settings.agents, Some(&identity.acp), &identity.acp)?;
        let offers = cx
            .global::<Host>()
            .runtime
            .offers
            .get(&identity.workspace, entry)
            .with(&identity.choices);
        Some((entry.clone(), offers))
    }

    /// Keep a pick made on an article's composer before its session exists
    /// as the article's agent's.
    pub fn set_article_choice(&mut self, path: &Path, choice: AgentChoice, cx: &mut Context<Self>) {
        let Some(identity) = self
            .article_identity(path)
            .map(|identity| identity.id.clone())
        else {
            return;
        };
        self.edit_identity(
            &identity,
            |identity| match choice {
                AgentChoice::Mode(mode) => identity.choices.mode = Some(mode),
                AgentChoice::Config { id, value } => {
                    identity.choices.config.insert(
                        id,
                        cydonia_acp::proto::SessionConfigOptionValue::ValueId {
                            value: value.as_str().into(),
                        },
                    );
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Whether the composer under the article at `path` has anywhere to send:
    /// its session is [`Self::reachable_session`], or it has none yet and
    /// there is an agent to open one on.
    pub fn thread_reachable(&self, path: &Path, cx: &App) -> bool {
        if self.thread_article(path).is_none() {
            return false;
        }
        match self
            .article_thread(path, cx)
            .and_then(|id| self.session(id, cx))
        {
            Some(chat) => self.reachable_session(chat),
            None => self.article_offer(path, cx).is_some(),
        }
    }

    /// Whether the composer under the article at `path` has nowhere to send
    /// for want of an agent: the article has no session yet, and no agent
    /// works in its project — see [`Self::article_identity`].
    pub fn article_wants_agent(&self, path: &Path, cx: &App) -> bool {
        self.settings.features.sessions
            && self.thread_article(path).is_some()
            && self.article_thread(path, cx).is_none()
            && self.article_identity(path).is_none()
    }

    /// The directory of the project holding the article at `path`, while
    /// article threads are on.
    pub fn article_cwd(&self, path: &Path) -> Option<PathBuf> {
        let (ix, _) = self.thread_article(path)?;
        Some(self.projects[ix].path.clone())
    }

    /// The project holding the article at `path`, and the article's id, while
    /// article threads are on.
    fn thread_article(&self, path: &Path) -> Option<(usize, String)> {
        if !self.settings.features.threads() {
            return None;
        }
        self.article_at(path)
            .map(|(ix, article)| (ix, article.id.clone()))
    }

    /// Send to the session filed under `record`, where one is held.
    pub fn send_to_record(&mut self, record: &str, content: String, cx: &mut Context<Self>) {
        if let Some(id) = self.session_by_key(record, cx).map(|chat| chat.id) {
            self.send(id, content, cx);
        }
    }

    /// Cancel the turn in flight in the session filed under `record`.
    pub fn cancel_record(&mut self, record: &str, cx: &mut Context<Self>) {
        if let Some(id) = self.session_by_key(record, cx).map(|chat| chat.id) {
            Host::run(cx, |runtime| runtime.cancel(id));
        }
    }

    /// Answer `wait` once the session it names is settled — see [`rail::Wait`].
    pub(super) fn wait_on(&self, wait: rail::Wait, cx: &mut Context<Self>) {
        let Some(id) = self.session_by_key(&wait.session, cx).map(|chat| chat.id) else {
            let _ = wait
                .reply
                .send(Err("the session is not open in Cydonia".to_owned()));
            return;
        };
        Host::run(cx, |runtime| runtime.wait(id, wait.reply));
    }

    /// Open a session on the agent named `agent` in the project at `path`,
    /// seeded with `content`, behind whatever the window shows.
    pub(super) fn start_in(
        &mut self,
        path: &Path,
        agent: &str,
        content: String,
        cx: &mut Context<Self>,
    ) -> Result<rail::Started, String> {
        let project = self.ids.intern(path);
        let ix = self
            .project_ix(project)
            .ok_or_else(|| "the project is no longer open".to_owned())?;
        if !self.settings.features.sessions {
            return Err("sessions are disabled".to_owned());
        }
        let id = if let Some(identity) = self.identity(agent).cloned() {
            if project != self.ids.intern(&identity.workspace) {
                return Err("the agent belongs to a different project".to_owned());
            }
            self.new_session_as(&identity.id, Some(content), None, false, cx)
        } else {
            let entry = named(&self.settings.agents, Some(agent), agent)
                .cloned()
                .ok_or_else(|| format!("no agent named {agent}"))?;
            self.new_session_in(ix, entry, Some(content), false, cx)
        }
        .ok_or_else(|| format!("could not start a session on {agent}"))?;

        Host::run(cx, |runtime| {
            let chat = runtime.session(id)?;
            if chat.mode == Mode::Terminal {
                if chat.connection == Connection::Lost {
                    return Some(Err(format!("could not start a terminal run on {agent}")));
                }
                return Some(
                    chat.navigation_key()
                        .map(|key| rail::Started {
                            id: key.into_owned(),
                            number: None,
                        })
                        .ok_or_else(|| "the terminal run has no ID".to_owned()),
                );
            }
            runtime.mint_record(id);
            let chat = runtime.session(id)?;
            Some(match (chat.filed(), chat.number) {
                (Some(id), Some(number)) => Ok(rail::Started {
                    id: id.to_owned(),
                    number: Some(number),
                }),
                _ => Err(
                    "the session opened but its project reference could not be saved".to_owned(),
                ),
            })
        })
        .ok_or_else(|| "the new session is no longer open".to_owned())?
    }

    /// Send a message with pictures. Each is kept in the project's assets and
    /// written into the message as a line of its own, which is what the
    /// transcript paints and what the prompt reads back out for the agent.
    pub fn send_attached(
        &mut self,
        id: u64,
        text: String,
        attachments: &[crate::model::media::Attachment],
        cx: &mut Context<Self>,
    ) {
        use crate::model::media;
        let Some(ix) = self.project_of(id) else {
            return;
        };
        let project = artifact::project::fs::Project::new(&self.projects[ix].path);
        let mut parts = vec![text.trim_end().to_owned()];
        if project.init().is_ok() {
            let dir = project.assets();
            parts.extend(
                attachments
                    .iter()
                    .filter_map(|attachment| media::keep_attachment(&dir, attachment))
                    .map(|path| media::line(&path)),
            );
        }
        parts.retain(|part| !part.is_empty());
        if !parts.is_empty() {
            self.send(id, parts.join("\n\n"), cx);
        }
    }

    /// Close the connection and keep the transcript. The row stays where it
    /// was, readable, and typing into it opens an agent again.
    /// Put a session away, or bring it back. Closing tears the agent down and
    /// keeps the transcript; opening it again is what reconnects.
    pub fn archive_session(&mut self, id: u64, archived: bool, cx: &mut Context<Self>) {
        if archived && let Some(chat) = self.session_entity(id).cloned() {
            chat.update(cx, |chat, cx| chat.stop_terminal(cx));
        }
        Host::run(cx, |runtime| match archived {
            true => runtime.close(id),
            false => runtime.unarchive(id),
        });
        self.prune_archived(cx);
    }

    pub fn rename_session(&mut self, id: u64, name: String, cx: &mut Context<Self>) {
        let name = name.trim();
        let name = (!name.is_empty()).then(|| name.to_owned());
        Host::run(cx, |runtime| runtime.rename(id, name));
        self.prune_archived(cx);
    }

    /// An agent's rename of its own session: the user's name where the user
    /// gave one, else the agent's title.
    pub fn retitle_record(&mut self, record: &str, title: String, cx: &mut Context<Self>) {
        let Some(id) = self.session_by_key(record, cx).map(|chat| chat.id) else {
            return;
        };
        Host::run(cx, |runtime| runtime.retitle(id, title));
    }

    pub fn close_session(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(chat) = self.session_entity(id).cloned() {
            chat.update(cx, |chat, cx| chat.stop_terminal(cx));
        }
        let Some(project) = self.project_of(id).map(|ix| &mut self.projects[ix]) else {
            return;
        };
        // Closing a session is what deletes it: leaving the file would put
        // the row back on the next launch.
        if let Some(record) = project.session(id, cx).and_then(|chat| chat.record.clone()) {
            let _ = project.store().remove_session(&record);
            let _ = session_preferences::forget_session(&project.path, &record);
        }
        project.sessions.retain(|held| held.id != id);
        Host::forget(cx, id);
        if project.active == Some(id) {
            // The view chooses the next entry in sidebar order, across all
            // kinds. Storage order can put an archived session first.
            project.active = None;
        }
        cx.notify();
    }

    /// Any session, in whichever project holds it.
    pub fn session<'a>(&self, id: u64, cx: &'a App) -> Option<&'a ChatSession> {
        Some(self.session_entity(id)?.read(cx))
    }

    /// The session `id`, as the entity every view drawing it observes.
    pub fn session_entity(&self, id: u64) -> Option<&Entity<ChatSession>> {
        self.projects
            .iter()
            .find_map(|project| project.session_entity(id))
    }

    /// Every open project's sessions, as the entities they are held in.
    pub fn chat_entities(&self) -> Vec<Entity<ChatSession>> {
        self.projects
            .iter()
            .flat_map(|project| &project.sessions)
            .map(|held| held.chat.clone())
            .collect()
    }

    /// Every open project's sessions, read.
    pub fn chats<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a ChatSession> + 'a {
        self.projects
            .iter()
            .flat_map(move |project| project.chats(cx))
    }

    /// Read session `id`'s turns back off disk, where they were left unloaded.
    /// `false` for no such session, or turns that would not read. Loading
    /// does not notify: nothing drawn changes until the turns are read.
    pub fn load_history(&self, id: u64, cx: &mut App) -> bool {
        self.session_entity(id).is_some() && Host::run(cx, |runtime| runtime.load_history(id))
    }

    pub fn session_by_key<'a>(&'a self, record: &str, cx: &'a App) -> Option<&'a ChatSession> {
        self.chats(cx)
            .find(|chat| chat.navigation_key().as_deref() == Some(record))
    }

    /// The id a session is filed under, minted if it has none — what a
    /// card sent to it writes down.
    pub fn mint_record(&self, id: u64, cx: &mut App) -> Option<String> {
        self.session_entity(id)?;
        Host::run(cx, |runtime| runtime.mint_record(id))
    }

    /// Pass on the session's [`TurnEnded`] as the workspace's, for as long as
    /// the session is held.
    fn follow_turns(&self, chat: &Entity<ChatSession>, cx: &mut Context<Self>) {
        cx.subscribe(chat, |_, _, event: &TurnEnded, cx| cx.emit(event.clone()))
            .detach();
    }

    pub fn with_session(&self, id: u64, cx: &mut App, f: impl FnOnce(&mut ChatSession)) {
        if let Some(chat) = self.session_entity(id).cloned() {
            chat.update(cx, |chat, cx| {
                f(chat);
                cx.notify();
            });
        }
    }

    /// Switch a session's mode — what the composer's mode picker reports.
    /// See [`runtime::Runtime::set_mode`]. A pick in a session an identity owns
    /// becomes the identity's; one in any other session, the project's
    /// default for its agent.
    pub fn set_session_mode(&mut self, id: u64, mode_id: String, cx: &mut Context<Self>) {
        let Some((identity, cwd, entry)) = Host::run(cx, |runtime| {
            let taken = runtime.set_mode(id, &mode_id);
            let chat = runtime.session(id).filter(|_| taken)?;
            Some((chat.identity.clone(), chat.cwd.clone(), chat.entry.clone()))
        }) else {
            return;
        };
        if let Some(identity) = identity.filter(|id| self.identity(id).is_some()) {
            self.edit_identity(
                &identity,
                |identity| identity.choices.mode = Some(mode_id),
                cx,
            );
        } else if let Err(error) = session_preferences::remember_mode(&cwd, &entry, &mode_id) {
            let text = format!("Could not save session default: {error}");
            Host::run(cx, |runtime| runtime.notice(id, true, &text));
        }
    }

    /// The same for a config option, which is where the model lives.
    pub fn set_session_config(
        &mut self,
        id: u64,
        config_id: String,
        value: SessionConfigOptionValue,
        cx: &mut Context<Self>,
    ) {
        let Some((identity, cwd, entry)) = Host::run(cx, |runtime| {
            let taken = runtime.set_config(id, &config_id, value.clone());
            let chat = runtime.session(id).filter(|_| taken)?;
            Some((chat.identity.clone(), chat.cwd.clone(), chat.entry.clone()))
        }) else {
            return;
        };
        if let Some(identity) = identity.filter(|id| self.identity(id).is_some()) {
            self.edit_identity(
                &identity,
                |identity| {
                    identity.choices.config.insert(config_id, value);
                },
                cx,
            );
        } else if let Err(error) =
            session_preferences::remember_config(&cwd, &entry, &config_id, value)
        {
            let text = format!("Could not save session default: {error}");
            Host::run(cx, |runtime| runtime.notice(id, true, &text));
        }
    }

    /// The session the chat pane would show. Gated, and it is the gate that
    /// matters most: sessions are read back off disk when a project opens,
    /// whatever the switch says, so without this a filed transcript would put
    /// the pane on screen with no composer under it.
    pub fn active_session<'a>(&self, cx: &'a App) -> Option<&'a ChatSession> {
        self.settings
            .features
            .sessions
            .then(|| self.active_project()?.active_session(cx))
            .flatten()
    }

    pub fn active_id(&self) -> Option<u64> {
        self.active_project().and_then(|project| project.active)
    }

    /// Whether the session in front has anywhere to send: it is talking to an
    /// agent already, or `settings.toml` still names the one it would start.
    ///
    /// Stronger than [`runtime::session::State::resumable`], which asks only whether the
    /// session was handed a command. A session outlives the agent it was
    /// opened on — uninstalled in Settings › Agents, or edited out of the
    /// file — and the copy of the entry it is holding says nothing about
    /// whether that command is still on this machine. What is left reads back
    /// and cannot be answered into, which is what the composer's absence has
    /// to mean.
    ///
    /// A live session is reachable whatever the file says. It is running: the
    /// agent was uninstalled out from under a conversation, and taking the
    /// composer away mid-turn would strand it.
    pub fn reachable(&self, cx: &App) -> bool {
        self.active_session(cx)
            .is_some_and(|chat| self.reachable_session(chat))
    }

    /// [`Self::reachable`] for `chat`, in front or not.
    pub fn reachable_session(&self, chat: &ChatSession) -> bool {
        chat.mode == Mode::Gui
            && (chat.live() || (chat.resumable() && self.agent_for(&chat.entry).is_some()))
    }
}
