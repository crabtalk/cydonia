//! The machines the window connects to, where `cydonia-server` runs: saved in
//! `machines.toml` in the config directory, each connected one's runtime
//! holding the window as one of its controllers, served the window services
//! in [`SERVES`], and followed by [`Host`].

use crate::model::{
    host::{Asks, Host},
    terminal::Place,
};
use anyhow::Context as _;
use bezel::gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use cupola::{
    Client,
    client::{
        controller::{Controller, Delegated, Reach, Route, Step},
        host::HostId,
        session::{Heartbeat, Status},
    },
};
use cydonia_server::{
    delegate::{Delegate, Prompt},
    remote::Remote,
};
use futures::{
    StreamExt as _,
    channel::mpsc::{self, UnboundedSender},
};
use protocol::{artboards, browser, editors, focus, frames, terminals, window::Served};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

/// The file the saved machines are kept in, in the config directory.
const FILE: &str = "machines.toml";
/// The window services the window serves each machine: those
/// [`Machines::serve`] registers on its client.
pub(crate) const SERVES: [Served; 6] = [
    Served::Browser,
    Served::Focus,
    Served::Editors,
    Served::Artboards,
    Served::Frames,
    Served::Terminals,
];

/// Every saved machine, and the side of each connected one the window holds.
pub struct Machines {
    controller: Controller<Delegated<Delegate>>,
    connected: HashMap<HostId, Connected>,
    /// ssh's prompts not yet taken by a window, oldest first.
    prompts: VecDeque<Prompt>,
    _tasks: [Task<()>; 2],
}

/// One saved machine, as the window lists it.
pub struct Machine {
    pub id: HostId,
    pub name: String,
    /// The ssh destination it is reached at. `None` for one run as a process
    /// on this machine.
    pub place: Option<String>,
    pub status: Status,
    /// What its connection is doing while it connects.
    pub step: Option<Step>,
    /// Why its connection ended, where it ended on its own.
    pub failure: Option<String>,
}

/// An ssh prompt waits for a window to answer it: see
/// [`Machines::take_prompt`].
pub struct Prompted;

/// A machine that had been connected stopped trying to reach it again, on its
/// own: not through [`Machines::disconnect`].
pub struct Lost(pub HostId);

/// A connected machine: what the window holds of it, and the task attaching
/// the window to it on every connection.
struct Connected {
    remote: Arc<Remote>,
    statuses: UnboundedSender<Status>,
    /// Whether its connection has been [`Status::Connected`].
    reached: bool,
    _attach: Task<()>,
}

struct Handle(Entity<Machines>);

impl Global for Handle {}

/// Install the machines, beside the other `init`s. Nothing is installed where
/// the saved machines do not read.
pub fn init(cx: &mut App) {
    match Machines::open(cx) {
        Ok(machines) => cx.set_global(Handle(machines)),
        Err(error) => eprintln!("machines: {error:#}"),
    }
}

/// The app's machines, where [`init`] installed them.
pub fn of(cx: &App) -> Option<Entity<Machines>> {
    Some(cx.try_global::<Handle>()?.0.clone())
}

impl Machines {
    fn open(cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let path = runtime::config::dir()
            .context("no config directory")?
            .join(FILE);
        let asks = Asks::of(cx);
        let (delegate, mut prompts) =
            Delegate::new(move |id, client| Self::serve(&asks, id, client));
        let (controller, runner) = Controller::open(
            path,
            Delegated::new(delegate),
            Heartbeat::default(),
            protocol::VERSION,
        )?;
        cx.background_spawn(runner).detach();
        let (_, mut changes) = controller.statuses();
        Ok(cx.new(|cx: &mut Context<Self>| {
            let prompted = cx.spawn(async move |this, cx| {
                while let Some(prompt) = prompts.next().await {
                    let held = this.update(cx, |this, cx| {
                        this.prompts.push_back(prompt);
                        cx.emit(Prompted);
                    });
                    if held.is_err() {
                        return;
                    }
                }
            });
            let changed = cx.spawn(async move |this, cx| {
                while let Some((id, status)) = changes.next().await {
                    let held = this.update(cx, |this, cx| {
                        if status.status() == Status::Disconnected {
                            if let Some(connected) = this.connected.remove(&id) {
                                Host::release(cx, id);
                                if connected.reached {
                                    cx.emit(Lost(id));
                                }
                            }
                        } else if let Some(connected) = this.connected.get_mut(&id) {
                            connected.reached |= status.status() == Status::Connected;
                            let _ = connected.statuses.unbounded_send(status.status());
                            Host::set_connected(cx, id, status.status() == Status::Connected);
                        }
                        cx.notify();
                    });
                    if held.is_err() {
                        return;
                    }
                }
            });
            Self {
                controller,
                connected: HashMap::new(),
                prompts: VecDeque::new(),
                _tasks: [prompted, changed],
            }
        }))
    }

    /// Answer [`SERVES`] on machine `id`'s `client` through `asks`.
    pub(crate) fn serve(asks: &Asks, id: HostId, client: &Client) {
        asks.register::<browser::Service>(id, client);
        asks.register::<focus::Service>(id, client);
        asks.register::<editors::Service>(id, client);
        asks.register::<artboards::Service>(id, client);
        asks.register::<frames::Service>(id, client);
        asks.register::<terminals::Service>(id, client);
    }

    /// Where a terminal on machine `id` runs, while it has a session: over
    /// its ssh master, or here for one reached on this machine.
    pub(crate) fn place(&self, id: HostId) -> Option<Place> {
        self.controller.with_transport(id, |route| match route {
            Route::Ssh(remote) => Place::Ssh(remote.control().clone()),
            Route::Local(_) => Place::Here,
        })
    }

    /// Every saved machine, in the order they were added.
    pub fn listed(&self) -> Vec<Machine> {
        self.controller
            .hosts()
            .into_iter()
            .map(|saved| {
                let status = self.controller.status(saved.id());
                Machine {
                    id: saved.id(),
                    name: saved.name().to_owned(),
                    place: match saved.reach() {
                        Reach::Ssh(host) => Some(host.to_string()),
                        Reach::Local => None,
                    },
                    status: status.status(),
                    step: status.step(),
                    failure: status.failure().map(str::to_owned),
                }
            })
            .collect()
    }

    /// The name saved machine `id` is listed under.
    pub fn name(&self, id: HostId) -> Option<String> {
        self.controller
            .hosts()
            .into_iter()
            .find(|saved| saved.id() == id)
            .map(|saved| saved.name().to_owned())
    }

    /// The saved machine reached over ssh at `destination`, saved under that
    /// name where none is.
    pub fn add(&mut self, destination: &str, cx: &mut Context<Self>) -> anyhow::Result<HostId> {
        let reach = Reach::Ssh(cupola::client::ssh::Host::new(destination)?);
        if let Some(saved) = self
            .controller
            .hosts()
            .into_iter()
            .find(|saved| *saved.reach() == reach)
        {
            return Ok(saved.id());
        }
        let id = self.controller.add(destination, reach)?;
        cx.notify();
        Ok(id)
    }

    /// Disconnect the machine and forget it, and the window its projects.
    pub fn remove(&mut self, id: HostId, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.connected.remove(&id);
        Host::drop_machine(cx, id);
        self.controller.remove(id)?;
        cx.notify();
        Ok(())
    }

    /// Connect to the machine, as a controller serving [`SERVES`], and
    /// follow it from a fresh snapshot.
    pub fn connect(&mut self, id: HostId, cx: &mut Context<Self>) -> anyhow::Result<()> {
        if self.connected.contains_key(&id) {
            return Ok(());
        }
        let client = self.controller.client(id)?;
        let remote = Arc::new(Remote::new(&client));
        let status = self.controller.status(id).status();
        Host::reach(cx, id, remote.clone());
        Host::set_connected(cx, id, status == Status::Connected);
        let (statuses, watched) = mpsc::unbounded();
        let _ = statuses.unbounded_send(status);
        let attaching = remote.clone();
        let attach =
            cx.background_spawn(async move { attaching.attach_on(watched, SERVES.to_vec()).await });
        self.connected.insert(
            id,
            Connected {
                remote,
                statuses,
                reached: status == Status::Connected,
                _attach: attach,
            },
        );
        cx.notify();
        Ok(())
    }

    pub fn disconnect(&mut self, id: HostId, cx: &mut Context<Self>) {
        if self.connected.remove(&id).is_some() {
            Host::release(cx, id);
        }
        self.controller.disconnect(id);
        cx.notify();
    }

    /// Make the window every connected machine's most recently active
    /// controller: it is the one in front.
    pub fn activate(&self, cx: &App) {
        for connected in self.connected.values() {
            let remote = connected.remote.clone();
            cx.background_spawn(async move {
                let _ = remote.activate().await;
            })
            .detach();
        }
    }

    /// The oldest ssh prompt no window has taken.
    pub fn take_prompt(&mut self) -> Option<Prompt> {
        self.prompts.pop_front()
    }
}

impl EventEmitter<Prompted> for Machines {}

impl EventEmitter<Lost> for Machines {}

impl Machine {
    /// Its status as the sidebar names it.
    pub fn label(&self) -> &'static str {
        match self.status {
            Status::Connecting => "Connecting",
            Status::Connected => "Attached",
            Status::Reconnecting => "Reconnecting",
            Status::Disconnected => "Gone",
        }
    }

    /// What its connection is doing, as a line under way: `None` once it is
    /// connected or gone.
    pub fn doing(&self) -> Option<String> {
        if !matches!(self.status, Status::Connecting | Status::Reconnecting) {
            return None;
        }
        let place = self.place.as_deref().unwrap_or(&self.name);
        Some(match self.step {
            None | Some(Step::Connecting) => format!("Connecting to {place}\u{2026}"),
            Some(Step::Checking) => "Checking the server\u{2026}".to_owned(),
            Some(Step::Fetching) => "Downloading the server\u{2026}".to_owned(),
            Some(Step::Uploading) => "Uploading the server\u{2026}".to_owned(),
            Some(Step::Starting) => "Starting the server\u{2026}".to_owned(),
        })
    }
}
