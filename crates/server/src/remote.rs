//! A machine as a controller holds it over Cupola: its services followed from
//! a snapshot, calls on them answered as they arrive, and the controller
//! attached again on every connection.

use cupola::{Client, Error, Events, Service, client::session::Status};
use futures::{
    Stream, StreamExt as _,
    stream::{self, BoxStream},
};
use protocol::{
    agent::Roster, agents, app, apps, article, articles, board, boards, canvas, canvases, design,
    designs, file, files, film, films, project, projects, session, sessions, table, tables,
    window::Served, windows,
};
use std::{future::Future, pin::pin, sync::Mutex};

/// One machine, reached through a [`Client`].
pub struct Remote {
    client: Client,
    pub sessions: sessions::Client,
    pub agents: agents::Client,
    pub projects: projects::Client,
    pub tables: tables::Client,
    pub articles: articles::Client,
    pub boards: boards::Client,
    pub canvases: canvases::Client,
    pub designs: designs::Client,
    pub films: films::Client,
    pub files: files::Client,
    pub apps: apps::Client,
    pub windows: windows::Client,
    /// The controller the client is attached as, while it is.
    controller: Mutex<Option<u64>>,
}

/// What following a machine yields.
pub enum Followed {
    /// Every service's snapshot, each in place of all held of it before.
    Snapshot(Box<Snapshot>),
    Event(Box<Event>),
}

/// What a machine's services held when it was followed, the projects' taken
/// first.
pub struct Snapshot {
    pub projects: projects::Snapshot,
    pub sessions: sessions::Snapshot,
    pub agents: agents::Snapshot,
    pub tables: tables::Snapshot,
    pub articles: articles::Snapshot,
    pub boards: boards::Snapshot,
    pub canvases: canvases::Snapshot,
    pub designs: designs::Snapshot,
    pub films: films::Snapshot,
    pub files: files::Snapshot,
}

/// One event a machine's service pushed.
pub enum Event {
    Session(session::Change),
    Agents(Roster),
    Project(project::Event),
    Table(table::Event),
    Article(article::Event),
    Board(board::Event),
    Canvas(canvas::Event),
    Design(design::Event),
    Film(film::Event),
    File(file::Event),
    App(app::Event),
}

impl Remote {
    pub fn new(client: &Client) -> Self {
        Self {
            client: client.clone(),
            sessions: client.service::<sessions::Service>().into(),
            agents: client.service::<agents::Service>().into(),
            projects: client.service::<projects::Service>().into(),
            tables: client.service::<tables::Service>().into(),
            articles: client.service::<articles::Service>().into(),
            boards: client.service::<boards::Service>().into(),
            canvases: client.service::<canvases::Service>().into(),
            designs: client.service::<designs::Service>().into(),
            films: client.service::<films::Service>().into(),
            files: client.service::<files::Service>().into(),
            apps: client.service::<apps::Service>().into(),
            windows: client.service::<windows::Service>().into(),
            controller: Mutex::new(None),
        }
    }

    /// Make call `request` on service `S`, sent now and answered once the
    /// answer arrives, across reconnections.
    pub fn call<S: Service>(
        &self,
        request: &S::Request,
    ) -> impl Future<Output = Result<S::Response, Error>> + Send + use<S> {
        self.client.service::<S>().send(request)
    }

    /// The machine's services: a snapshot of them all, then every event
    /// after it. A server started afresh, or an event that does not decode,
    /// is followed from a new snapshot. Ends when the client is closed.
    pub fn follow(&self) -> BoxStream<'static, Followed> {
        let clients = Clients {
            sessions: self.sessions.clone(),
            agents: self.agents.clone(),
            projects: self.projects.clone(),
            tables: self.tables.clone(),
            articles: self.articles.clone(),
            boards: self.boards.clone(),
            canvases: self.canvases.clone(),
            designs: self.designs.clone(),
            films: self.films.clone(),
            files: self.files.clone(),
            apps: self.apps.clone(),
        };
        stream::unfold(
            None::<BoxStream<'static, Result<Event, Error>>>,
            move |mut events| {
                let clients = clients.clone();
                async move {
                    loop {
                        let Some(following) = events.as_mut() else {
                            match clients.follow().await {
                                Ok((snapshot, followed)) => {
                                    return Some((
                                        Followed::Snapshot(Box::new(snapshot)),
                                        Some(followed),
                                    ));
                                }
                                Err(Error::Restarted) => continue,
                                Err(_) => return None,
                            }
                        };
                        match following.next().await {
                            Some(Ok(event)) => {
                                return Some((Followed::Event(Box::new(event)), events));
                            }
                            Some(Err(_)) => events = None,
                            None => return None,
                        }
                    }
                }
            },
        )
        .boxed()
    }

    /// Attach as a controller serving `serves` each time `statuses` turns to
    /// [`Status::Connected`]: the machine detaches a controller when its
    /// connection ends. Ends with `statuses`.
    pub async fn attach_on(&self, statuses: impl Stream<Item = Status>, serves: Vec<Served>) {
        let mut statuses = pin!(statuses);
        let mut connected = false;
        while let Some(status) = statuses.next().await {
            let was = std::mem::replace(&mut connected, status == Status::Connected);
            if !connected {
                *self.controller.lock().unwrap() = None;
            } else if !was {
                let attached = self.windows.attach(serves.clone()).await.ok();
                *self.controller.lock().unwrap() = attached;
            }
        }
    }

    /// Make this client the machine's most recently active controller: its
    /// window is the one in front. Nothing while it is not attached.
    pub async fn activate(&self) -> Result<(), Error> {
        let controller = *self.controller.lock().unwrap();
        match controller {
            Some(controller) => self.windows.activate(controller).await,
            None => Ok(()),
        }
    }
}

/// The clients of the services a machine is followed through.
#[derive(Clone)]
struct Clients {
    sessions: sessions::Client,
    agents: agents::Client,
    projects: projects::Client,
    tables: tables::Client,
    articles: articles::Client,
    boards: boards::Client,
    canvases: canvases::Client,
    designs: designs::Client,
    films: films::Client,
    files: files::Client,
    apps: apps::Client,
}

impl Clients {
    /// Every service's snapshot, the projects' first, and the events of all
    /// of them pushed after each one's.
    async fn follow(&self) -> Result<(Snapshot, BoxStream<'static, Result<Event, Error>>), Error> {
        let (projects, project_events) = self.projects.follow().await?;
        let (sessions, session_events) = self.sessions.follow().await?;
        let (agents, agent_events) = self.agents.follow().await?;
        let (tables, table_events) = self.tables.follow().await?;
        let (articles, article_events) = self.articles.follow().await?;
        let (boards, board_events) = self.boards.follow().await?;
        let (canvases, canvas_events) = self.canvases.follow().await?;
        let (designs, design_events) = self.designs.follow().await?;
        let (films, film_events) = self.films.follow().await?;
        let (files, file_events) = self.files.follow().await?;
        let ((), app_events) = self.apps.follow().await?;
        let events = stream::select_all([
            each(project_events, Event::Project),
            each(session_events, Event::Session),
            each(agent_events, Event::Agents),
            each(table_events, Event::Table),
            each(article_events, Event::Article),
            each(board_events, Event::Board),
            each(canvas_events, Event::Canvas),
            each(design_events, Event::Design),
            each(film_events, Event::Film),
            each(file_events, Event::File),
            each(app_events, Event::App),
        ])
        .boxed();
        let snapshot = Snapshot {
            projects,
            sessions,
            agents,
            tables,
            articles,
            boards,
            canvases,
            designs,
            films,
            files,
        };
        Ok((snapshot, events))
    }
}

/// `events`, each made an [`Event`] by `event`.
fn each<S: Service>(
    events: Events<S>,
    event: fn(S::Event) -> Event,
) -> BoxStream<'static, Result<Event, Error>> {
    events.map(move |pushed| pushed.map(event)).boxed()
}
