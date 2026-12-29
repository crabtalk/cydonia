use super::*;
use bezel::gpui::{self, AppContext as _, Entity, TestAppContext};

struct Pages {
    shown: Shown,
    running: usize,
    /// Whether it may be stopped.
    rests: bool,
}

impl Runs for Pages {
    fn shown(&mut self) -> &mut Shown {
        &mut self.shown
    }

    fn running(&self) -> usize {
        self.running
    }

    fn may_rest(&self) -> bool {
        self.rests
    }

    fn rest(&mut self) {
        self.running = 0;
    }
}

fn left(running: usize, rests: bool, cx: &mut TestAppContext) -> Entity<Pages> {
    cx.update(|cx| {
        let view = cx.new(|_| Pages {
            shown: Shown::default(),
            running,
            rests,
        });
        Running::note(view.downgrade(), cx);
        view
    })
}

#[gpui::test]
fn past_the_most_the_pages_longest_off_screen_stop(cx: &mut TestAppContext) {
    let held = left(MOST, false, cx);
    let oldest = left(2, true, cx);
    assert_eq!(oldest.read_with(cx, |view, _| view.running), 0);
    assert_eq!(held.read_with(cx, |view, _| view.running), MOST);

    held.update(cx, |view, _| view.running = MOST - 2);
    let first = left(2, true, cx);
    assert_eq!(first.read_with(cx, |view, _| view.running), 2);
    let second = left(2, true, cx);
    assert_eq!(first.read_with(cx, |view, _| view.running), 0);
    assert_eq!(second.read_with(cx, |view, _| view.running), 2);
}
