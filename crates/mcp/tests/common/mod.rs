//! A scratch project, and a server over it, torn down when the test ends.

use cydonia_mcp::{
    Server,
    rail::{self, Change, Request},
};
use protocol::window::Shown;
use std::{
    ops::Deref,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// A [`artifact::testing::Scratch`] the tools can be served over.
pub struct Scratch(artifact::testing::Scratch);

impl Deref for Scratch {
    type Target = artifact::testing::Scratch;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Scratch {
    pub fn new(name: &str) -> Self {
        Self(artifact::testing::Scratch::new(name))
    }

    /// Put a board in it, the way the app's own store does.
    pub fn store_create(&self, name: &str, key: &str) -> Option<artifact::board::Board> {
        use artifact::project::Project as _;
        self.store()
            .create_board(name, key, artifact::board::View::Lanes)
            .ok()
    }

    /// A server with every tool set on it — the same call the app makes, and
    /// holding no project, because a call says which one it is about.
    ///
    /// Puts the scratch directory on the rail, which is what a call naming a
    /// project needs: the tools reach the projects cydonia has open, and a
    /// test that skipped this would be testing a directory the app never
    /// opened. Left on beside whatever else is held, so a test with two
    /// scratches can have a call name the one it is not bound to.
    /// Every door open. What each switch withholds is its own test — see
    /// `a_read_only_server_offers_no_way_to_write` and
    /// `deleting_is_withheld_until_its_own_switch_is_on` — and a helper that
    /// held one shut would make every other test about the switch.
    pub fn server(&self) -> Server {
        Rail::also(self.path());
        Server::with_entry_tools().deletes(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            true,
        )))
    }
}

/// A rail with no runtime behind it: what the tools asked for, in the order
/// they asked, and whatever the runtime is meant to be holding.
///
/// A process-wide set, which is what the rail is — so a test asserts about the
/// paths it made itself rather than about the length of the list. Under
/// `cargo nextest` each test has the statics to itself anyway.
pub struct Rail;

type Hand = Box<dyn Fn(Request) -> Result<(), String> + Send + Sync>;

static ASKED: Mutex<Vec<Change>> = Mutex::new(Vec::new());
/// The sessions sent to, with what was sent.
static SENT: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static OPEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static AGENTS: Mutex<Vec<rail::Agent>> = Mutex::new(Vec::new());
static SHOWN: Mutex<Vec<Shown>> = Mutex::new(Vec::new());
/// What answers the requests the reads above do not.
static HAND: Mutex<Option<Hand>> = Mutex::new(None);

impl Rail {
    /// Install the recorder, and say what the runtime is holding.
    pub fn holding(open: &[&Path]) -> Self {
        rail::install(Self::record);
        *OPEN.lock().unwrap() = open.iter().map(PathBuf::from).collect();
        Self
    }

    /// Put one more project on the rail, leaving what is already there.
    pub fn also(path: &Path) {
        rail::install(Self::record);
        let mut open = OPEN.lock().unwrap();
        if !open.iter().any(|held| held == path) {
            open.push(path.to_path_buf());
        }
    }

    /// Say which agents the runtime offers.
    pub fn agents(agents: Vec<rail::Agent>) {
        rail::install(Self::record);
        *AGENTS.lock().unwrap() = agents;
    }

    /// Say what the window has on screen.
    pub fn shown(shown: Vec<Shown>) {
        rail::install(Self::record);
        *SHOWN.lock().unwrap() = shown;
    }

    /// Answer starts, waits, browser calls and changes with `hand`, after
    /// the change is recorded.
    pub fn answering(hand: impl Fn(Request) -> Result<(), String> + Send + Sync + 'static) {
        rail::install(Self::record);
        *HAND.lock().unwrap() = Some(Box::new(hand));
    }

    pub fn asked(&self) -> Vec<Change> {
        ASKED.lock().unwrap().clone()
    }

    fn record(request: Request) -> Result<(), String> {
        match request {
            Request::Open(reply) => drop(reply.send(OPEN.lock().unwrap().clone())),
            Request::Agents(reply) => drop(reply.send(AGENTS.lock().unwrap().clone())),
            Request::Shown(reply) => drop(reply.send(Ok(SHOWN.lock().unwrap().clone()))),
            Request::BoardView(reply) => drop(reply.send(artifact::board::View::Lanes)),
            Request::Send(delivery) => {
                SENT.lock()
                    .unwrap()
                    .push((delivery.session, delivery.message));
                drop(delivery.reply.send(Ok(())));
            }
            request => {
                if let Request::Change(change) = &request {
                    ASKED.lock().unwrap().push(change.clone());
                }
                if let Some(hand) = HAND.lock().unwrap().as_ref() {
                    return hand(request);
                }
            }
        }
        Ok(())
    }

    pub fn was_asked(&self, change: Change) -> bool {
        self.asked().contains(&change)
    }

    /// Whether `message` was sent to the session filed under `session`.
    pub fn was_sent(&self, session: &str, message: &str) -> bool {
        SENT.lock()
            .unwrap()
            .iter()
            .any(|(to, sent)| to == session && sent == message)
    }
}
