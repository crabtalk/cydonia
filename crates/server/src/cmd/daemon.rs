use crate::machine::Machine;
use cupola::{Server, server::daemon::Daemon};
use futures::future::{self, Either};
use std::pin::pin;

/// Serves the machine from `daemon`'s directory, speaking
/// [`protocol::VERSION`], until accepting a connection fails.
pub fn run(daemon: &Daemon) -> anyhow::Result<()> {
    let (server, runner) = Server::new(protocol::VERSION);
    let machine = Machine::load(&server);
    machine.serve_tools();
    futures::executor::block_on(async {
        let (served, polled) = (pin!(daemon.run(&server)), pin!(machine.poll()));
        let served = future::select(served, polled);
        match future::select(runner, served).await {
            Either::Left(((), _)) => Ok(()),
            Either::Right((Either::Left((served, _)), _)) => Ok(served?),
            Either::Right((Either::Right(((), _)), _)) => Ok(()),
        }
    })
}
