//! Cydonia's contract with a machine: the services its runtime answers, and
//! the state and events they carry. Builds without the runtime, a store or an
//! async runtime, so any client of a machine can link it.

use agent::Agent;
use artifact::{
    kind::Kind,
    session::{record::Record, summary::Summary},
};
use choices::{Choices, Offers};
use cydonia_acp_proto::SessionConfigOptionValue;
use project::Project;
use session::{Change, Opening, Settled, State};
use std::path::PathBuf;

/// The protocol version a client and a machine exchange when one attaches.
/// Any change to a service's requests, responses, events or snapshot changes
/// it.
pub const VERSION: u32 = 3;

pub mod agent;
pub mod choices;
pub mod project;
pub mod session;

cupola::service! {
    /// The sessions a machine runs and the agents they talk to.
    pub service sessions {
        const NAME = "sessions";
        type Event = Change;
        type Snapshot = Vec<State>;
        /// Open a session; answers its id. One shown in the transcript is
        /// filed and gets an agent at once; a terminal run is the window's to
        /// start.
        fn open(opening: Opening) -> u64;
        /// Hold a filed session, idle. Its transcript is read when the record
        /// is given, and left on disk otherwise.
        fn restore(
            cwd: PathBuf,
            entry: Agent,
            stored: Result<Record, Summary>,
            identity: Option<(String, Choices)>
        ) -> u64;
        /// A new session holding `source`'s turns before `before`.
        fn fork(source: u64, before: usize) -> Option<u64>;
        /// Let a session go, and its agent with it. Its file stays.
        fn remove(session: u64);
        /// Let a session go and delete its file and its choices, after every
        /// write already asked for.
        fn delete(session: u64);
        /// Run the session as `identity`, with its choices.
        fn adopt(session: u64, identity: String, preferences: Choices);
        /// Read the transcript back off disk; `false` where it would not read.
        fn load_history(session: u64) -> bool;
        /// Leave an archived session's transcript on disk, where what is on
        /// disk is what it holds. `saving` is a draft write on its way.
        fn unload_history(session: u64, saving: bool);
        /// The id the session is filed under, minted and written now if it has
        /// none.
        fn mint_record(session: u64) -> Option<String>;
        /// Give the session a written file, even before its first prompt.
        fn retain(session: u64) -> Option<String>;
        /// Save a conversation after its first prompt or fork.
        fn flush(session: u64);
        fn set_draft(session: u64, draft: String);
        /// Write the draft.
        fn save_draft(session: u64);
        /// Cut the transcript back to before the user message at `at`, and
        /// answer that message.
        fn rewind(session: u64, at: usize) -> Option<String>;
        /// Point the session at an agent again.
        fn resume(session: u64);
        /// Archive: close the connection and keep the transcript.
        fn close(session: u64);
        fn unarchive(session: u64);
        /// Send now, or queue for whenever there is an agent to send it to.
        fn send(session: u64, content: String);
        /// The turn the session ended on, once nothing is in flight or queued.
        fn settled(session: u64) -> Option<Settled>;
        /// Cancel the turn in flight.
        fn cancel(session: u64);
        /// What the agent offers the session, and what it is on.
        fn offered(session: u64) -> Offers;
        /// Switch the agent's mode; answers whether the agent offers it.
        fn set_mode(session: u64, mode: String) -> bool;
        /// Set a config option; answers whether the agent offers it.
        fn set_config(session: u64, config: String, value: SessionConfigOptionValue) -> bool;
        /// Say something in the session's transcript.
        fn notice(session: u64, failed: bool, text: String);
        /// Answer the pending permission request with this option.
        fn respond_permission(session: u64, option: String);
        /// Take back the `ix`th waiting prompt, and answer it.
        fn unqueue(session: u64, ix: usize) -> Option<String>;
        fn rename(session: u64, name: Option<String>);
        /// The agent's rename of its own session.
        fn retitle(session: u64, title: String);
        fn label(session: u64, labels: Vec<String>);
        /// Point the session at the program it runs now.
        fn set_entry(session: u64, entry: Agent);
        /// Whether a terminal run's process failed.
        fn terminal(session: u64, failed: bool);
    }
}

cupola::service! {
    /// The projects a machine holds open: their stores, the numbers their
    /// entries are referred to by, and the labels those entries carry.
    pub service projects {
        const NAME = "projects";
        type Event = project::Event;
        type Snapshot = Vec<Project>;
        /// Open the project at `path`; answers it. A path to a directory
        /// already open answers that project and opens nothing.
        fn open_project(path: PathBuf) -> Project;
        /// Close the project opened at `path`, or at another path to its
        /// directory.
        fn close_project(path: PathBuf);
        /// The project-wide number entry `id` of `kind` is referred to by,
        /// issued on first ask. `None` where the project's registry cannot be
        /// read or written.
        fn number(project: PathBuf, kind: Kind, id: String) -> Option<u64>;
        /// Give the entry exactly `labels`, normalised. A session is named by
        /// the record it is filed under.
        fn label_entry(project: PathBuf, kind: Kind, id: String, labels: Vec<String>);
        /// Rename label `from` to `to` on every entry of every open project.
        /// Onto a label already in use, the two become one.
        fn rename_label(from: String, to: String);
        /// Take label `name` off every entry of every open project.
        fn delete_label(name: String);
    }
}
