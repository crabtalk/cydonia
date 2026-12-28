use crate::model::{
    pages::{Address, CAP, Pages, Read},
    project::Machine,
};
use bezel::gpui::Task;
use futures::FutureExt as _;
use protocol::app::{Page, Reach};
use std::rc::Rc;

fn address(uri: &str) -> Address {
    Address {
        machine: Machine::Local,
        server: "up".into(),
        project: None,
        uri: uri.into(),
    }
}

/// A page of `size` bytes, read.
fn read(size: usize) -> Read {
    let page = Page {
        html: "a".repeat(size),
        reach: Reach::default(),
        border: None,
    };
    let read = Task::ready(Ok(Rc::new(page))).shared();
    read.clone().now_or_never().unwrap().unwrap();
    read
}

#[test]
fn pages_past_the_cap_are_dropped_least_recently_asked_for_first() {
    let mut pages = Pages::default();
    pages.hold(address("a"), read(CAP / 2));
    pages.hold(address("b"), read(CAP / 2 + 1));
    assert!(pages.held(&address("a")).is_some());
    pages.hold(address("c"), read(1));
    assert!(pages.held(&address("b")).is_none());
    assert!(pages.held(&address("a")).is_some());
    assert!(pages.held(&address("c")).is_some());
}

#[test]
fn a_page_that_failed_is_asked_for_again() {
    let mut pages = Pages::default();
    let failed: Read = Task::ready(Err("gone".into())).shared();
    failed.clone().now_or_never();
    pages.hold(address("a"), failed);
    assert!(pages.held(&address("a")).is_none());
}
