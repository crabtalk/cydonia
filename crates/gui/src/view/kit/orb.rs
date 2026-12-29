//! The orb a session's turn in flight wears, wherever the session is drawn:
//! its transcript, its sidebar row, the composer's activity line, a busy
//! card.

use crate::model::session::ChatSession;
use artifact::session::chat::ChatItem;
use bezel::{
    agent::orbs::{OrbSize, OrbState, engine::Frame, orb_element},
    gpui::{App, Window, prelude::*},
    motion::Painter,
};
use protocol::session::Connection;
use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    rc::Rc,
    time::Duration,
};

/// What the orb is drawn on: 30 frames a second while a turn is in flight,
/// claimed for a third of a second at a time and renewed by the render it
/// drives. A turn that ends stops rendering the row, the claim lapses, and the
/// app's clock parks itself.
const ORB_FPS: f32 = 30.;
const ORB_LEASE: Duration = Duration::from_millis(300);

/// The orb a session asking for permission wears, and no turn in flight does.
pub(crate) const ASKING: OrbState = OrbState::Breathing;

/// The still frame an orb holds where it does not turn — the engine's own
/// convention, and a pose rather than the empty t = 0 arrangement.
const ORB_STILL: f32 = 0.6;

/// A turn in flight, as its orb is drawn: which of the twelve, how long it has
/// been running, and the buffer it paints into.
#[derive(IntoElement)]
pub(crate) struct Working {
    pub(crate) state: OrbState,
    pub(crate) since: Duration,
    /// Whether it turns, or holds the still frame.
    pub(crate) moving: bool,
    pub(crate) frame: Rc<RefCell<Frame>>,
}

impl Working {
    /// The turn `chat` has in flight.
    pub(crate) fn of(chat: &ChatSession) -> Self {
        Self {
            state: of(chat),
            since: chat.elapsed().unwrap_or_default(),
            moving: moving(chat),
            frame: chat.mark.clone(),
        }
    }
}

/// Claims its frames for the view it is drawn in, whichever entity's context
/// the element was built in.
impl RenderOnce for Working {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = match self.moving && !cx.reduce_motion() {
            true => {
                Painter::from(window.current_view()).lease(ORB_FPS, ORB_LEASE, cx);
                self.since.as_secs_f32()
            }
            false => ORB_STILL,
        };
        orb_element(self.state, OrbSize::Inline, t, &self.frame).into_any_element()
    }
}

/// Whether `chat`'s agent is at work: not while it waits for an answer or its
/// machine is not connected.
pub(crate) fn moving(chat: &ChatSession) -> bool {
    let running = match chat.connection {
        Connection::Connecting => true,
        Connection::Lost => false,
        Connection::Idle | Connection::Live => chat.streaming,
    };
    running && chat.reached && chat.permission.is_none()
}

/// Which orb a session's turn in flight wears, off the question's hash as
/// [`crate::view::component::transcript::working_word`] is: a shape rerolled per frame would be twelve loaders playing at once,
/// and one picked per place would have the sidebar and the transcript showing
/// the same turn as two different things.
///
/// The word and the shape are picked apart rather than paired — there are
/// forty of one and twelve of the other, and pairing them would cost the words
/// their variety.
pub(crate) fn of(chat: &ChatSession) -> OrbState {
    // The turn in flight opened at the last thing asked — which is where
    // `turns` starts one too, and 0 for a session that was never asked
    // anything.
    let at = chat
        .items
        .iter()
        .rposition(|item| matches!(item, ChatItem::User(_)))
        .unwrap_or(0);
    let question = chat
        .items
        .get(at)
        .and_then(ChatItem::text)
        .unwrap_or_default();
    of_text(question)
}

/// The same choice, made from any text — a card's own words, where there is no
/// session and so no question to make it from.
///
/// Stable for the same text: an orb that changed shape between frames would
/// read as the work changing.
pub(crate) fn of_text(asked: &str) -> OrbState {
    let all = OrbState::ALL_STATES;
    let at = asked_hash(asked) % (all.len() - 1);
    match all.iter().position(|state| *state == ASKING) {
        Some(asking) if at >= asking => all[at + 1],
        _ => all[at],
    }
}

/// The question, as a number to pick with.
pub(crate) fn asked_hash(question: &str) -> usize {
    let mut hash = DefaultHasher::new();
    question.hash(&mut hash);
    hash.finish() as usize
}
