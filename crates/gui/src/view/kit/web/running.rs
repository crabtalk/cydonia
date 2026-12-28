//! The web pages running off screen: MCP Apps' and canvases'.

use bezel::gpui::{App, Context, EntityId, Global, Subscription, WeakEntity, Window};

/// How many run at once, unless more are on screen.
const MOST: usize = 6;

/// A view that runs web pages.
pub(crate) trait Runs: Sized + 'static {
    fn shown(&mut self) -> &mut Shown;
    /// How many pages it runs.
    fn running(&self) -> usize;
    /// Whether its pages may be stopped, which none on screen may.
    fn may_rest(&self) -> bool;
    /// Stop its pages. They start again the next time it is drawn.
    fn rest(&mut self);
}

/// Lives for as long as a view is painted, and tells when it is not.
#[derive(Default)]
pub(crate) struct Shown(Option<(EntityId, Subscription)>);

impl Shown {
    pub(crate) fn is_some(&self) -> bool {
        self.0.is_some()
    }

    /// Take `view` as on screen until it is no longer painted. Called from its
    /// `render`.
    pub(crate) fn track<T: Runs>(view: &mut T, window: &mut Window, cx: &mut Context<T>) {
        // gpui drops the state of an element in the first frame that does not
        // paint it.
        let painted = window.use_keyed_state("painted", cx, |_, _| ());
        let id = painted.entity_id();
        if view
            .shown()
            .0
            .as_ref()
            .is_some_and(|(shown, _)| *shown == id)
        {
            return;
        }
        let left = cx.observe_release(&painted, |view, _, cx| {
            view.shown().0 = None;
            if view.running() > 0 {
                Running::note(cx.weak_entity(), cx);
            }
        });
        view.shown().0 = Some((id, left));
    }
}

/// How many pages a view runs, and whether they may be stopped; none once it
/// is gone.
type State = dyn Fn(&App) -> Option<(usize, bool)>;

/// One view's pages, asked of without its type.
struct Held {
    view: EntityId,
    state: Box<State>,
    rest: Box<dyn Fn(&mut App)>,
}

/// Those longest off screen first.
#[derive(Default)]
pub(crate) struct Running(Vec<Held>);

impl Global for Running {}

impl Running {
    /// `view` started a page, or left the screen: stop those past [`MOST`],
    /// once what is being updated is done.
    pub(crate) fn note<T: Runs>(view: WeakEntity<T>, cx: &mut App) {
        let held = &mut cx.default_global::<Self>().0;
        held.retain(|held| held.view != view.entity_id());
        let asked = view.clone();
        held.push(Held {
            view: view.entity_id(),
            state: Box::new(move |cx| {
                let view = asked.upgrade()?;
                let view = view.read(cx);
                Some((view.running(), view.may_rest()))
            }),
            rest: Box::new(move |cx| {
                view.update(cx, |view, _| view.rest()).ok();
            }),
        });
        cx.defer(Self::settle);
    }

    fn settle(cx: &mut App) {
        let held = std::mem::take(&mut cx.default_global::<Self>().0);
        let mut live: Vec<_> = held
            .into_iter()
            .filter_map(|held| {
                let (pages, may_rest) = (held.state)(cx)?;
                (pages > 0).then_some((held, pages, may_rest))
            })
            .collect();
        let mut running: usize = live.iter().map(|(_, pages, _)| pages).sum();
        live.retain(|(held, pages, may_rest)| {
            let stops = running > MOST && *may_rest;
            if stops {
                running -= pages;
                (held.rest)(cx);
            }
            !stops
        });
        cx.global_mut::<Self>().0 = live.into_iter().map(|(held, ..)| held).collect();
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/running_pages.rs"]
mod tests;
