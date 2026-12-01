use cydonia_runtime::windows::{Controller, Windows};
use futures::FutureExt as _;
use protocol::{focus, window::Started};
use std::path::PathBuf;

/// Serve `focus` from `controller`, answering every start with `id`.
fn serving(windows: &Windows, controller: Controller, id: &'static str) {
    windows.serve::<focus::Service>(controller, move |_| {
        async move {
            Ok(focus::Response::start(Ok(Started {
                id: id.to_owned(),
                number: None,
            })))
        }
        .boxed()
    });
}

/// Which controller a start reached, or why none did.
fn started(windows: &Windows) -> Result<String, String> {
    let asked = windows.call::<focus::Service>(focus::Request::start {
        project: PathBuf::from("/p"),
        agent: "a".to_owned(),
        message: "m".to_owned(),
    })?;
    match futures::executor::block_on(asked)? {
        focus::Response::start(started) => Ok(started?.id),
        _ => Err("another operation".to_owned()),
    }
}

#[test]
fn a_call_no_window_serves_is_refused() {
    let windows = Windows::default();
    assert!(started(&windows).is_err());
    windows.attach();
    assert!(started(&windows).is_err());
}

#[test]
fn a_call_goes_to_the_window_serving_it_that_was_active_most_recently() {
    let windows = Windows::default();
    let first = windows.attach();
    serving(&windows, first, "first");
    let second = windows.attach();
    serving(&windows, second, "second");
    assert_eq!(started(&windows), Ok("second".to_owned()));

    windows.activate(first);
    assert_eq!(started(&windows), Ok("first".to_owned()));

    windows.detach(first);
    assert_eq!(started(&windows), Ok("second".to_owned()));
}

#[test]
fn a_window_that_does_not_serve_a_call_is_never_asked() {
    let windows = Windows::default();
    let serves = windows.attach();
    serving(&windows, serves, "serves");
    let other = windows.attach();
    windows.activate(other);
    assert_eq!(started(&windows), Ok("serves".to_owned()));
}
