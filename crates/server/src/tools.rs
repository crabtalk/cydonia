//! The MCP tools this machine serves to the agents it runs, over the
//! projects of its agent identities, and the rail they reach the runtime by.

use crate::machine::Machine;
use mcp::rail::{self, Change, Request};
use protocol::sessions::Handler as _;
use runtime::{
    Runtime,
    agent::serve,
    identity::{Shelf, Store as _},
};
use std::path::PathBuf;

impl Machine {
    /// Opens the MCP door. The projects on the rail are the workspaces of the
    /// identities kept when this is called, and the agents it offers are
    /// those identities. The tools that change or delete are withheld.
    pub fn serve_tools(&self) {
        let identities = Shelf::all();
        let mut workspaces: Vec<PathBuf> = identities
            .iter()
            .map(|identity| identity.workspace.clone())
            .collect();
        workspaces.sort();
        workspaces.dedup();
        rail::set_open(workspaces);
        rail::set_agents(identities.iter().map(rail::Agent::from).collect());
        let machine = self.clone();
        rail::install(move |request| machine.answer(request));
        serve::serve(true);
    }

    fn answer(&self, request: Request) -> Result<(), String> {
        match request {
            Request::Change(Change::Send { session, message }) => {
                self.on_record(&session, |runtime, id| {
                    if runtime.load_history(id) {
                        runtime.send(id, message);
                    }
                })
            }
            Request::Change(Change::Rename { session, title }) => {
                self.on_record(&session, |runtime, id| runtime.retitle(id, title))
            }
            Request::Change(Change::Label { session, labels }) => {
                self.on_record(&session, |runtime, id| runtime.label(id, labels))
            }
            Request::Change(Change::Cancel { session }) => {
                self.on_record(&session, |runtime, id| runtime.cancel(id))
            }
            Request::Wait(wait) => {
                self.on_record(&wait.session, |runtime, id| runtime.wait(id, wait.reply))
            }
            Request::Change(Change::Open(_) | Change::Close(_)) => {
                Err("cydonia-server does not open or close projects".to_owned())
            }
            Request::Start(_) => Err("cydonia-server does not start sessions".to_owned()),
        }
    }

    /// Runs `f` on the session filed under `record`; refused where none is
    /// held.
    fn on_record(&self, record: &str, f: impl FnOnce(&mut Runtime, u64)) -> Result<(), String> {
        self.with(|runtime| {
            let id = runtime
                .by_record(record)
                .ok_or_else(|| format!("no session filed under {record} is open"))?;
            f(runtime, id);
            Ok(())
        })
    }
}
