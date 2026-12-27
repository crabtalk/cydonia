//! The pages of MCP Apps, as their servers sent them: one copy of each,
//! whichever calls show it.

use crate::model::{host::Host, project::Machine};
use bezel::gpui::{App, Global, SharedString, Task};
use futures::{FutureExt as _, future::Shared};
use protocol::{
    app::{Event, Page},
    apps::Request,
};
use std::{path::PathBuf, rc::Rc};

/// How much HTML is held, in bytes, past the page last asked for.
const CAP: usize = 32 * 1024 * 1024;

/// A page being read, or read.
pub type Read = Shared<Task<Result<Rc<Page>, SharedString>>>;

/// Where a page is.
#[derive(Clone, PartialEq, Eq)]
pub struct Address {
    pub machine: Machine,
    pub server: String,
    /// The project a server that is a command runs in.
    pub project: Option<PathBuf>,
    pub uri: String,
}

/// Least recently asked for first.
#[derive(Default)]
pub struct Pages(Vec<(Address, Read)>);

impl Global for Pages {}

impl Pages {
    /// The page at `address`, asked of its server unless it is held.
    pub fn read(address: Address, cx: &mut App) -> Read {
        if let Some(read) = cx.default_global::<Self>().held(&address) {
            return read;
        }
        let Address {
            machine,
            server,
            project,
            uri,
        } = address.clone();
        let answer = Host::ask(cx, machine, move |ticket| Request::page {
            server,
            project,
            uri,
            ticket,
        });
        let read = cx
            .spawn(async move |_| match answer.await {
                Ok(Event::Page { page, .. }) => page.map(Rc::new).map_err(SharedString::from),
                _ => Err("its machine is not connected".into()),
            })
            .shared();
        cx.global_mut::<Self>().hold(address, read.clone());
        read
    }

    /// Have the pages of `server` on `machine` asked for again.
    pub fn forget(machine: Machine, server: &str, cx: &mut App) {
        cx.default_global::<Self>()
            .0
            .retain(|(at, _)| at.machine != machine || at.server != server);
    }

    /// Have the pages of every server on `machine` asked for again.
    pub fn forget_all(machine: Machine, cx: &mut App) {
        cx.default_global::<Self>()
            .0
            .retain(|(at, _)| at.machine != machine);
    }

    /// The page held for `address`. One that failed is not.
    pub(crate) fn held(&mut self, address: &Address) -> Option<Read> {
        let ix = self.0.iter().position(|(at, _)| at == address)?;
        let held = self.0.remove(ix);
        if matches!(held.1.peek(), Some(Err(_))) {
            return None;
        }
        self.0.push(held.clone());
        Some(held.1)
    }

    /// Hold `read`, and drop the least recently asked for past [`CAP`].
    pub(crate) fn hold(&mut self, address: Address, read: Read) {
        let size = |read: &Read| match read.peek() {
            Some(Ok(page)) => page.html.len(),
            _ => 0,
        };
        let mut held: usize = self.0.iter().map(|(_, read)| size(read)).sum();
        while held > CAP {
            held -= size(&self.0.remove(0).1);
        }
        self.0.push((address, read));
    }
}

#[cfg(test)]
#[path = "../../tests/unit/pages.rs"]
mod tests;
