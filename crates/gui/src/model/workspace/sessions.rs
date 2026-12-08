//! The agent sessions running in a project, and what a turn does to one.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::{
    host::Host,
    project::HeldSession,
    session::SessionId,
    terminal::{Exited, Titled},
    workspace::Member,
};
use artifact::{kind::Kind, session::mode::Mode};
use bezel::gpui::{ClipboardItem, Entity};
use protocol::{
    agent::{Agent, Interactive},
    choices::Offers,
    session::Opening,
    sessions,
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
    ) -> Task<Option<SessionId>> {
        let Some(ix) = self.active else {
            return Task::ready(None);
        };
        self.new_session_in(ix, entry, seed, true, cx)
    }

    /// Put the link to turns `from..=to` of a session, from 1, on the
    /// clipboard, filing the session first so it has the number the link
    /// names.
    pub fn copy_turn_link(
        &mut self,
        id: SessionId,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        self.mint_record(id, cx)
            .answered(self, cx, move |this, minted, cx| {
                minted?;
                let link = this.session(id, cx)?.turn_link(from, to)?;
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                Some(())
            })
            .detach();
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
    ) -> Task<Option<SessionId>> {
        let Some(open) = self.projects.get(ix) else {
            return Task::ready(None);
        };
        let opening = Opening {
            entry,
            cwd: open.path.clone(),
            mode: Mode::Gui,
            preferences: None,
            seed,
            identity: None,
            article: None,
        };
        self.start_session(ix, front, opening, cx)
    }

    /// Open `opening` in the project at `ix`. `front` puts it in front of its
    /// project. A terminal run is started by the runtime, through
    /// [`Self::run_terminal`].
    pub(super) fn start_session(
        &mut self,
        ix: usize,
        front: bool,
        opening: Opening,
        cx: &mut Context<Self>,
    ) -> Task<Option<SessionId>> {
        if !self.settings.features.sessions || ix >= self.projects.len() {
            return Task::ready(None);
        }
        let (project, machine) = (self.projects[ix].id, self.projects[ix].machine);
        Host::call(cx, machine, sessions::Request::open { opening }).answered(
            self,
            cx,
            move |this, opened, cx| {
                let sessions::Response::open(id) = opened else {
                    return None;
                };
                this.hold_opened(project, SessionId { machine, id }, front, cx)
            },
        )
    }

    /// Hold `session`, just opened, in `project`; `front` puts it in front
    /// of the project.
    pub(super) fn hold_opened(
        &mut self,
        project: ProjectId,
        session: SessionId,
        front: bool,
        cx: &mut Context<Self>,
    ) -> Option<SessionId> {
        let ix = self.project_ix(project)?;
        self.hold_session(ix, session, cx)?;
        if front {
            self.projects[ix].active = Some(session.id);
        }
        self.prune_archived_for(Some(Kind::Session), cx);
        cx.notify();
        Some(session)
    }

    /// Hold `session` in the project at `ix`, where it holds it not yet.
    /// Nothing where its machine does not hold it.
    pub(super) fn hold_session(
        &mut self,
        ix: usize,
        session: SessionId,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        if self.projects[ix].session_entity(session.id).is_some() {
            return Some(());
        }
        let held = HeldSession::show(session, cx)?;
        self.projects[ix].sessions.push(held);
        if let Some(launch) = self.parked_terminals.remove(&session) {
            self.run_terminal(session, launch, cx);
        }
        cx.notify();
        Some(())
    }

    /// Run terminal session `session` as `launch` says, in this window, on
    /// its machine: once the window holds it, where it holds it not yet. Its
    /// row goes when its process exits.
    pub(super) fn run_terminal(
        &mut self,
        session: SessionId,
        launch: Option<Interactive>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.session_entity(session).cloned() else {
            self.parked_terminals.insert(session, launch);
            return;
        };
        chat.update(cx, |chat, cx| chat.start_terminal(launch.as_ref(), cx));
        let failed = chat
            .read(cx)
            .terminal
            .as_ref()
            .is_some_and(|buffer| buffer.read(cx).state.failed());
        Host::call(
            cx,
            session.machine,
            sessions::Request::terminal {
                session: session.id,
                failed,
            },
        )
        .detach();
        if let Some(buffer) = chat.read(cx).terminal.clone() {
            cx.subscribe(&buffer, move |_, _, _: &Exited, cx| {
                let workspace = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        if let Some(member) = workspace.member_of_session(session, cx) {
                            workspace.drop_from_spaces(&member, cx);
                        }
                        workspace.close_session(session, cx);
                    });
                });
            })
            .detach();
            cx.subscribe(&buffer, move |_, buffer, _: &Titled, cx| {
                if let Some(title) = buffer.read(cx).emulator.title().map(str::to_owned) {
                    let title = sessions::Request::terminal_title {
                        session: session.id,
                        title,
                    };
                    Host::call(cx, session.machine, title).detach();
                }
            })
            .detach();
        }
    }

    /// The member that names a session wherever it is open — what finds the
    /// tab holding it.
    pub fn member_of_session(&self, session: SessionId, cx: &App) -> Option<Member> {
        self.member_of(
            self.project_of(session)?,
            super::Showing::Session(session),
            cx,
        )
    }

    /// Give a session the name that keeps, and write its file — what anything
    /// pointing at a session from outside the process needs.
    pub fn retain_session(
        &mut self,
        id: SessionId,
        cx: &mut Context<Self>,
    ) -> Task<Option<String>> {
        Host::call(cx, id.machine, sessions::Request::retain { session: id.id }).answered(
            self,
            cx,
            |_, retained, cx| {
                let sessions::Response::retain(record) = retained else {
                    return None;
                };
                cx.notify();
                record
            },
        )
    }

    /// Keep the session in front on disk, and remember it as its project's
    /// last entry.
    ///
    /// Called from [`Cydonia::save_panel_layout`], which is the only thing
    /// that runs often enough to catch a quit: nothing else writes a session's
    /// record between the one that opened it and the one that closes it.
    pub fn retain_active_session(&mut self, id: SessionId, cx: &mut Context<Self>) {
        self.retain_session(id, cx)
            .answered(self, cx, move |this, record, cx| {
                let (Some(ix), Some(record)) = (this.project_of(id), record) else {
                    return;
                };
                this.note_landing(ix, Kind::Session, record, cx);
                cx.notify();
            })
            .detach();
    }

    pub fn fork_session(&mut self, source: SessionId, before: usize, cx: &mut Context<Self>) {
        if !self.settings.features.sessions {
            return;
        }
        let Some(project) = self.project_of(source).map(|ix| self.projects[ix].id) else {
            return;
        };
        let machine = source.machine;
        self.mint_record(source, cx)
            .answered(self, cx, move |this, minted, cx| {
                minted?;
                let fork = sessions::Request::fork {
                    source: source.id,
                    before,
                };
                Host::call(cx, machine, fork)
                    .answered(this, cx, move |this, forked, cx| {
                        let sessions::Response::fork(Some(id)) = forked else {
                            return;
                        };
                        let fork = SessionId { machine, id };
                        let Some(ix) = this.project_ix(project) else {
                            return;
                        };
                        if this.hold_session(ix, fork, cx).is_some() {
                            this.select_session(fork, cx);
                        }
                    })
                    .detach();
                Some(())
            })
            .detach();
    }

    /// See [`protocol::sessions::Handler::rewind`].
    pub fn rewind_session(
        &mut self,
        id: SessionId,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Task<Option<String>> {
        if self.session_entity(id).is_none() {
            return Task::ready(None);
        }
        let rewind = sessions::Request::rewind { session: id.id, at };
        Host::call(cx, id.machine, rewind).answered(self, cx, |_, rewound, _| match rewound {
            sessions::Response::rewind(text) => text,
            _ => None,
        })
    }

    pub fn set_draft(&mut self, id: SessionId, draft: String, cx: &mut Context<Self>) {
        self.load_history(id, cx)
            .answered(self, cx, move |this, loaded, cx| {
                if loaded {
                    this.write_draft(id, draft, cx);
                }
            })
            .detach();
    }

    /// Give session `id`, its turns read, `draft`, written once typing
    /// pauses.
    fn write_draft(&mut self, id: SessionId, draft: String, cx: &mut Context<Self>) {
        if self.session(id, cx).is_none_or(|chat| chat.draft == draft) {
            return;
        }
        // Coalesce typing into one write once it pauses.
        let save = cx.spawn(async move |workspace, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            let _ = workspace.update(cx, |_, cx| {
                Host::call(
                    cx,
                    id.machine,
                    sessions::Request::save_draft { session: id.id },
                )
                .detach()
            });
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.with_session(id, cx, |chat| chat.draft_save = None);
                workspace.prune_archived(cx);
            });
        });
        let set = sessions::Request::set_draft {
            session: id.id,
            draft,
        };
        Host::call(cx, id.machine, set).detach();
        self.with_session(id, cx, |chat| chat.draft_save = Some(save));
    }

    /// Every project's sessions are on show, so picking one brings its project
    /// forward with it.
    pub fn select_session(&mut self, id: SessionId, cx: &mut Context<Self>) {
        if self.project_of(id).is_none() {
            return;
        }
        self.load_history(id, cx)
            .answered(self, cx, move |this, loaded, cx| {
                if loaded {
                    this.bring_session_forward(id, cx);
                }
            })
            .detach();
    }

    /// Put session `id`, its turns read, in front of its project and the
    /// project in front.
    fn bring_session_forward(&mut self, id: SessionId, cx: &mut Context<Self>) {
        let Some(ix) = self.project_of(id) else {
            return;
        };
        self.projects[ix].active = Some(id.id);
        self.active = Some(ix);
        // A session with no file yet is not somewhere to come back to.
        if let Some(record) = self.projects[ix]
            .session(id.id, cx)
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
    pub(crate) fn wake_session(&mut self, id: SessionId, cx: &mut Context<Self>) {
        if !self.settings.features.sessions {
            return;
        }
        // A terminal run with no process running starts again on its agent
        // session.
        if self.session(id, cx).is_some_and(|chat| {
            chat.reached
                && chat.idle()
                && !chat.closed
                && match chat.mode {
                    Mode::Terminal => chat.terminal.is_none(),
                    Mode::Gui => chat.resumable(),
                }
        }) {
            Host::call(cx, id.machine, sessions::Request::resume { session: id.id }).detach();
        }
    }

    /// Where the open project holding `session` is listed.
    pub fn project_of(&self, session: SessionId) -> Option<usize> {
        self.projects.iter().position(|project| {
            self.ids.machine(project.id) == session.machine
                && project.session_entity(session.id).is_some()
        })
    }

    /// Send to a session, starting an agent for it when it has none — typing
    /// into a session read back from disk is what picks it up again.
    pub fn send(&mut self, id: SessionId, content: String, cx: &mut Context<Self>) {
        if self.session(id, cx).is_some_and(|chat| chat.reached) {
            // The runtime says in the session why a send is refused.
            let deliver = sessions::Request::deliver {
                session: id.id,
                content,
            };
            self.call(id.machine, deliver, cx).detach();
        }
    }

    /// Answer the permission session `id` asks for with `option`. Nothing
    /// while its machine is not connected.
    pub fn respond_permission(&mut self, id: SessionId, option: String, cx: &mut Context<Self>) {
        if self.session(id, cx).is_some_and(|chat| chat.reached) {
            let respond = sessions::Request::respond_permission {
                session: id.id,
                option,
            };
            Host::call(cx, id.machine, respond).detach();
        }
    }

    /// Note what was sent to session `id`, from the window or a tool: the
    /// `/` command it opens with where the agent offers one, the preview tab
    /// kept, and the session as its project's last entry.
    pub(super) fn sent(&mut self, id: SessionId, content: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.session(id, cx) else {
            return;
        };
        let command = content
            .strip_prefix('/')
            .and_then(|rest| rest.split_whitespace().next())
            .filter(|name| chat.commands.iter().any(|command| command.name == *name))
            .map(|name| (chat.entry.name.clone(), name.to_owned()));
        let (minted, record) = (chat.record.clone(), chat.filed().map(str::to_owned));
        if let Some((agent, command)) = command {
            self.sent_command(agent, command);
        }
        if let Some(minted) = minted {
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
    pub fn article_session(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Option<SessionId>> {
        match self.article_thread(path, cx) {
            Some(id) => Task::ready(Some(id)),
            None => self.new_article_session(path, cx),
        }
    }

    /// Send `content` to [`Self::article_session`].
    pub fn send_to_article(&mut self, path: &Path, content: String, cx: &mut Context<Self>) {
        self.article_session(path, cx)
            .answered(self, cx, |this, id, cx| {
                if let Some(id) = id {
                    this.send(id, content, cx);
                }
            })
            .detach();
    }

    /// The newest session opened under the article at `path`, opening none.
    /// Nothing while article threads are off.
    pub fn article_thread(&self, path: &Path, cx: &App) -> Option<SessionId> {
        let (ix, article) = self.thread_article(path)?;
        self.projects[ix]
            .chats(cx)
            .filter(|chat| chat.article.as_deref() == Some(article.as_str()))
            .max_by_key(|chat| chat.touched())
            .map(|chat| chat.session)
    }

    /// Open another session under the article at `path`, as the article's
    /// agent — see [`Self::article_identity`]. The article shows it from then
    /// on — see [`Self::article_thread`].
    pub fn new_article_session(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Option<SessionId>> {
        let Some((ix, article)) = self.thread_article(path) else {
            return Task::ready(None);
        };
        let Some(identity) = self.article_identity(path).cloned() else {
            return Task::ready(None);
        };
        let Some(entry) =
            Agent::named(&self.settings.agents, Some(&identity.acp), &identity.acp).cloned()
        else {
            return Task::ready(None);
        };
        let opening = Opening {
            entry,
            cwd: identity.workspace.clone(),
            mode: Mode::Gui,
            preferences: Some(identity.choices.clone()),
            seed: None,
            identity: Some(identity.id.clone()),
            article: Some(article),
        };
        let (project, machine) = (self.projects[ix].id, self.projects[ix].machine);
        Host::call(cx, machine, sessions::Request::open { opening }).answered(
            self,
            cx,
            move |this, opened, cx| {
                let sessions::Response::open(id) = opened else {
                    return None;
                };
                let session = SessionId { machine, id };
                let ix = this.project_ix(project)?;
                this.hold_session(ix, session, cx)?;
                Some(session)
            },
        )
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
        let entry = Agent::named(&self.settings.agents, Some(&identity.acp), &identity.acp)?;
        let offers =
            Host::offers(cx, Machine::Local, &identity.workspace, entry).with(&identity.choices);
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

    /// Send a message with pictures. Each is kept in the project's assets and
    /// written into the message as a line of its own, which is what the
    /// transcript paints and what the prompt reads back out for the agent.
    pub fn send_attached(
        &mut self,
        id: SessionId,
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
    pub fn archive_session(&mut self, id: SessionId, archived: bool, cx: &mut Context<Self>) {
        if archived && let Some(chat) = self.session_entity(id).cloned() {
            chat.update(cx, |chat, cx| chat.stop_terminal(cx));
        }
        let request = match archived {
            true => sessions::Request::close { session: id.id },
            false => sessions::Request::unarchive { session: id.id },
        };
        Host::call(cx, id.machine, request).detach();
        self.prune_archived(cx);
    }

    pub fn rename_session(&mut self, id: SessionId, name: String, cx: &mut Context<Self>) {
        let name = name.trim();
        let name = (!name.is_empty()).then(|| name.to_owned());
        let rename = sessions::Request::rename {
            session: id.id,
            name,
        };
        Host::call(cx, id.machine, rename).detach();
        self.prune_archived(cx);
    }

    pub fn close_session(&mut self, id: SessionId, cx: &mut Context<Self>) {
        if let Some(chat) = self.session_entity(id).cloned() {
            chat.update(cx, |chat, cx| chat.stop_terminal(cx));
        }
        let Some(project) = self.project_of(id).map(|ix| &mut self.projects[ix]) else {
            return;
        };
        project.sessions.retain(|held| held.id != id);
        Host::call(cx, id.machine, sessions::Request::delete { session: id.id }).detach();
        Host::forget(cx, id);
        if project.active == Some(id.id) {
            // The view chooses the next entry in sidebar order, across all
            // kinds. Storage order can put an archived session first.
            project.active = None;
        }
        cx.notify();
    }

    /// Any session, in whichever project holds it.
    pub fn session<'a>(&self, id: SessionId, cx: &'a App) -> Option<&'a ChatSession> {
        Some(self.session_entity(id)?.read(cx))
    }

    /// Session `id`, as the entity every view drawing it observes.
    pub fn session_entity(&self, id: SessionId) -> Option<&Entity<ChatSession>> {
        self.projects[self.project_of(id)?].session_entity(id.id)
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
    /// Answers `false` for no such session, or turns that would not read.
    /// Loading does not notify: nothing drawn changes until the turns are
    /// read.
    pub fn load_history(&self, id: SessionId, cx: &mut App) -> Task<bool> {
        if self.session_entity(id).is_none() {
            return Task::ready(false);
        }
        Host::call(
            cx,
            id.machine,
            sessions::Request::load_history { session: id.id },
        )
        .answered_in_app(cx, |loaded, _| {
            matches!(loaded, sessions::Response::load_history(true))
        })
    }

    pub fn session_by_key<'a>(&'a self, record: &str, cx: &'a App) -> Option<&'a ChatSession> {
        self.chats(cx)
            .find(|chat| chat.navigation_key().as_deref() == Some(record))
    }

    /// The id a session is filed under, minted if it has none — what a
    /// card sent to it writes down.
    pub fn mint_record(&self, id: SessionId, cx: &mut App) -> Task<Option<String>> {
        if self.session_entity(id).is_none() {
            return Task::ready(None);
        }
        let mint = sessions::Request::mint_record { session: id.id };
        Host::call(cx, id.machine, mint).answered_in_app(cx, |minted, _| match minted {
            sessions::Response::mint_record(record) => record,
            _ => None,
        })
    }

    pub fn with_session(&self, id: SessionId, cx: &mut App, f: impl FnOnce(&mut ChatSession)) {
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
    pub fn set_session_mode(&mut self, id: SessionId, mode_id: String, cx: &mut Context<Self>) {
        let owner = self.session_owner(id, cx);
        let set = sessions::Request::set_mode {
            session: id.id,
            mode: mode_id.clone(),
            default: owner.is_none(),
        };
        Host::call(cx, id.machine, set)
            .answered(self, cx, move |this, taken, cx| {
                let taken = matches!(taken, sessions::Response::set_mode(true));
                if let Some(identity) = owner.filter(|_| taken) {
                    this.edit_identity(
                        &identity,
                        |identity| identity.choices.mode = Some(mode_id),
                        cx,
                    );
                }
            })
            .detach();
    }

    /// The same for a config option, which is where the model lives.
    pub fn set_session_config(
        &mut self,
        id: SessionId,
        config_id: String,
        value: SessionConfigOptionValue,
        cx: &mut Context<Self>,
    ) {
        let owner = self.session_owner(id, cx);
        let set = sessions::Request::set_config {
            session: id.id,
            config: config_id.clone(),
            value: value.clone(),
            default: owner.is_none(),
        };
        Host::call(cx, id.machine, set)
            .answered(self, cx, move |this, taken, cx| {
                let taken = matches!(taken, sessions::Response::set_config(true));
                if let Some(identity) = owner.filter(|_| taken) {
                    this.edit_identity(
                        &identity,
                        |identity| {
                            identity.choices.config.insert(config_id, value);
                        },
                        cx,
                    );
                }
            })
            .detach();
    }

    /// The kept agent identity whose choices session `id` takes, if any: the
    /// one it runs as, while it runs that identity's program.
    fn session_owner(&self, id: SessionId, cx: &App) -> Option<String> {
        let session = self.session(id, cx)?;
        let identity = self.identity(session.identity.as_deref()?)?;
        identity.runs(&session.entry).then(|| identity.id.clone())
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

    pub fn active_id(&self) -> Option<SessionId> {
        let project = self.active_project()?;
        Some(SessionId {
            machine: project.machine,
            id: project.active?,
        })
    }

    /// Whether the session in front has anywhere to send: it is talking to an
    /// agent already, or `settings.toml` still names the one it would start.
    ///
    /// Stronger than [`protocol::session::State::resumable`], which asks only whether the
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
        let installed = match chat.session.machine {
            Machine::Local => self.agent_for(&chat.entry).is_some(),
            Machine::Saved(_) => true,
        };
        chat.reached && chat.mode == Mode::Gui && (chat.live() || (chat.resumable() && installed))
    }
}
