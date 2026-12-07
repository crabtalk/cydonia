use crate::machine::Machine;
use cupola::{Attachment, Handle, Server, Service};
use futures::{
    FutureExt as _,
    future::{self, Either},
};
use protocol::{artboards, browser, editors, focus, terminals, window::Served, windows};
use runtime::windows::{Controller, Windows};

impl Machine {
    /// Answer [`windows::Service`] on `server`: a controller attached over a
    /// connection serves the runtime the window services it names, through
    /// `server`'s client, until that connection ends.
    pub(crate) fn answer_windows(&self, server: &Server) {
        let windows = self.with(|runtime| runtime.windows.clone());
        let spawner = server.spawner();
        let browser = server.service::<browser::Service>();
        let artboards = server.service::<artboards::Service>();
        let terminals = server.service::<terminals::Service>();
        let focus = server.service::<focus::Service>();
        let editors = server.service::<editors::Service>();
        server.register_attached::<windows::Service, _, _>(move |request, attachment| {
            let response = match request {
                windows::Request::attach { serves } => {
                    let controller = windows.attach();
                    for served in serves {
                        match served {
                            Served::Browser => forward(&windows, controller, &browser, &attachment),
                            Served::Artboards => {
                                forward(&windows, controller, &artboards, &attachment)
                            }
                            Served::Terminals => {
                                forward(&windows, controller, &terminals, &attachment)
                            }
                            Served::Focus => forward(&windows, controller, &focus, &attachment),
                            Served::Editors => forward(&windows, controller, &editors, &attachment),
                        }
                    }
                    let ended = attachment.ended();
                    let detaching = windows.clone();
                    spawner.spawn(async move {
                        ended.await;
                        detaching.detach(controller);
                    });
                    windows::Response::attach(controller.0)
                }
                windows::Request::activate { controller } => {
                    windows.activate(Controller(controller));
                    windows::Response::activate(())
                }
                windows::Request::detach { controller } => {
                    windows.detach(Controller(controller));
                    windows::Response::detach(())
                }
                windows::Request::Snapshot => windows::Response::Snapshot(()),
            };
            future::ready(Ok(response))
        });
    }
}

/// Serve `S` for `controller` by asking `client`, refused once `attachment`
/// has ended.
fn forward<S: Service>(
    windows: &Windows,
    controller: Controller,
    client: &Handle<S>,
    attachment: &Attachment,
) {
    let client = client.clone();
    let attachment = attachment.clone();
    windows.serve::<S>(controller, move |request| {
        let answer = client.send(&request);
        let ended = attachment.ended();
        async move {
            match future::select(answer.boxed(), ended.boxed()).await {
                Either::Left((answer, _)) => answer.map_err(|error| error.to_string()),
                Either::Right(((), _)) => Err(format!("the window serving {} is gone", S::NAME)),
            }
        }
        .boxed()
    });
}
