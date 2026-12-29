use crate::machine::Machine;
use cupola::{Attachment, Error, Handle, Server, Service};
use futures::{FutureExt as _, future};
use protocol::{artboards, browser, editors, focus, frames, terminals, window::Served, windows};
use runtime::windows::{Controller, Windows};

impl Machine {
    /// Answer [`windows::Service`] on `server`: a controller attached over a
    /// connection serves the runtime the window services it names, through
    /// `server`'s client, until that connection ends.
    pub(crate) fn answer_windows(&self, server: &Server) {
        let (windows, waker) = self.with(|runtime| (runtime.windows.clone(), runtime.waker()));
        let spawner = server.spawner();
        let browser = server.service::<browser::Service>();
        let artboards = server.service::<artboards::Service>();
        let frames = server.service::<frames::Service>();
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
                            Served::Frames => forward(&windows, controller, &frames, &attachment),
                            Served::Terminals => {
                                forward(&windows, controller, &terminals, &attachment)
                            }
                            Served::Focus => forward(&windows, controller, &focus, &attachment),
                            Served::Editors => forward(&windows, controller, &editors, &attachment),
                        }
                    }
                    let ended = attachment.ended();
                    let (detaching, waker) = (windows.clone(), waker.clone());
                    spawner.spawn(async move {
                        ended.await;
                        detaching.detach(controller);
                        waker.notify_one();
                    });
                    windows::Response::attach(controller.0)
                }
                windows::Request::activate { controller } => {
                    windows.activate(Controller(controller));
                    windows::Response::activate(())
                }
                windows::Request::detach { controller } => {
                    windows.detach(Controller(controller));
                    waker.notify_one();
                    windows::Response::detach(())
                }
                windows::Request::Snapshot => windows::Response::Snapshot(()),
            };
            future::ready(Ok(response))
        });
    }
}

/// Serve `S` for `controller` by asking `client` over `attachment` alone: a
/// call is refused once that connection has ended, and never reaches a window
/// over a later one.
fn forward<S: Service>(
    windows: &Windows,
    controller: Controller,
    client: &Handle<S>,
    attachment: &Attachment,
) {
    let client = client.clone();
    let attachment = attachment.clone();
    windows.serve::<S>(controller, move |request| {
        client
            .send_over(&request, &attachment)
            .map(|answer| match answer {
                Err(Error::Detached) => Err(format!("the window serving {} is gone", S::NAME)),
                answer => answer.map_err(|error| error.to_string()),
            })
            .boxed()
    });
}
