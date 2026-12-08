use artifact::kind::Kind;
use cydonia_runtime::windows::{Controller, Windows};
use futures::FutureExt as _;
use protocol::{focus, window::Shown};
use std::path::PathBuf;

/// Serve `focus` from `controller`, showing one entry with id `id`.
fn serving(windows: &Windows, controller: Controller, id: &'static str) {
    windows.serve::<focus::Service>(controller, move |_| {
        async move {
            Ok(focus::Response::shown(vec![Shown {
                project: PathBuf::from("/p"),
                kind: Kind::Article,
                id: id.to_owned(),
                focused: true,
            }]))
        }
        .boxed()
    });
}

/// Which controller a call reached, or why none did.
fn reached(windows: &Windows) -> Result<String, String> {
    let asked = windows.call::<focus::Service>(focus::Request::shown {})?;
    match futures::executor::block_on(asked)? {
        focus::Response::shown(shown) => shown
            .into_iter()
            .next()
            .map(|shown| shown.id)
            .ok_or_else(|| "nothing shown".to_owned()),
        _ => Err("another operation".to_owned()),
    }
}

#[test]
fn a_call_no_window_serves_is_refused() {
    let windows = Windows::default();
    assert!(reached(&windows).is_err());
    windows.attach();
    assert!(reached(&windows).is_err());
}

#[test]
fn a_call_goes_to_the_window_serving_it_that_was_active_most_recently() {
    let windows = Windows::default();
    let first = windows.attach();
    serving(&windows, first, "first");
    let second = windows.attach();
    serving(&windows, second, "second");
    assert_eq!(reached(&windows), Ok("second".to_owned()));

    windows.activate(first);
    assert_eq!(reached(&windows), Ok("first".to_owned()));

    windows.detach(first);
    assert_eq!(reached(&windows), Ok("second".to_owned()));
}

#[test]
fn a_window_that_does_not_serve_a_call_is_never_asked() {
    let windows = Windows::default();
    let serves = windows.attach();
    serving(&windows, serves, "serves");
    let other = windows.attach();
    windows.activate(other);
    assert_eq!(reached(&windows), Ok("serves".to_owned()));
}
