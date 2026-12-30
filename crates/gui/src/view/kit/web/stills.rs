//! The last picture of each MCP App's page, drawn over one started again until
//! it is ready. They are held in memory alone: a page may show what its server
//! keeps private.

use crate::model::project::Machine;
use bezel::gpui::{App, Global, Pixels, RenderImage, Size};
use std::sync::Arc;

/// The most the pictures hold, in bytes.
const CAP: usize = 96 * 1024 * 1024;

/// The page of one call, by the call's machine and id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) machine: Machine,
    pub(crate) call: String,
}

/// A page as it was last drawn.
#[derive(Clone)]
pub(crate) struct Still {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) size: Size<Pixels>,
    /// Whether it was drawn on a dark theme.
    pub(crate) dark: bool,
}

impl Still {
    fn bytes(&self) -> usize {
        self.image.as_bytes(0).map_or(0, <[u8]>::len)
    }
}

/// Least recently used first.
pub(crate) struct Stills {
    held: Vec<(Key, Still)>,
    cap: usize,
}

impl Default for Stills {
    fn default() -> Self {
        Self {
            held: Vec::new(),
            cap: CAP,
        }
    }
}

impl Global for Stills {}

impl Stills {
    pub(crate) fn of(key: &Key, cx: &mut App) -> Option<Still> {
        let held = &mut cx.default_global::<Self>().held;
        let at = held.iter().position(|(of, _)| of == key)?;
        let found = held.remove(at);
        let still = found.1.clone();
        held.push(found);
        Some(still)
    }

    /// Hold `still` in place of the one held for `key`. One over the cap alone
    /// is not held.
    pub(crate) fn keep(key: Key, still: Still, cx: &mut App) {
        let stills = cx.default_global::<Self>();
        let mut gone: Vec<_> = stills.held.extract_if(.., |(of, _)| *of == key).collect();
        if still.bytes() <= stills.cap {
            stills.held.push((key, still));
        }
        let mut total: usize = stills.held.iter().map(|(_, still)| still.bytes()).sum();
        while total > stills.cap {
            let oldest = stills.held.remove(0);
            total -= oldest.1.bytes();
            gone.push(oldest);
        }
        for (_, still) in gone {
            cx.drop_image(still.image, None);
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/stills.rs"]
mod tests;
