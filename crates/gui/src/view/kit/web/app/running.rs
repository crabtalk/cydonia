//! The pages running in sessions, across every view of one.

use crate::view::kit::web::app::AppFrame;
use bezel::gpui::{App, Entity, Global, WeakEntity};

/// How many run at once, unless more are on screen.
const MOST: usize = 6;

/// Those longest off screen first.
#[derive(Default)]
pub(super) struct Running(Vec<WeakEntity<AppFrame>>);

impl Global for Running {}

impl Running {
    /// `page` started, or left the screen: stop those past [`MOST`], once what
    /// is being updated is done.
    pub(super) fn note(page: WeakEntity<AppFrame>, cx: &mut App) {
        let held = &mut cx.default_global::<Self>().0;
        held.retain(|held| *held != page);
        held.push(page);
        cx.defer(Self::settle);
    }

    fn settle(cx: &mut App) {
        let mut running: Vec<Entity<AppFrame>> = Vec::new();
        for page in std::mem::take(&mut cx.default_global::<Self>().0) {
            running.extend(page.upgrade().filter(|page| page.read(cx).is_live()));
        }
        let mut past = running.len().saturating_sub(MOST);
        running.retain(|page| {
            let stops = past > 0 && page.read(cx).may_rest();
            if stops {
                past -= 1;
                page.update(cx, |page, _| page.rest());
            }
            !stops
        });
        cx.global_mut::<Self>().0 = running.iter().map(Entity::downgrade).collect();
    }
}
