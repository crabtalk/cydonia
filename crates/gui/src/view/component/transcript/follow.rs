use bezel::gpui::{Div, FollowMode, IntoElement, ListState, Pixels, canvas, prelude::*, px};

/// Upward input releases following even inside GPUI's one-pixel bottom tolerance.
pub(super) fn viewport(state: &ListState, content: Div) -> impl IntoElement {
    let scrolled = state.clone();
    let drag = state.clone();
    content
        .id("transcript-scroll")
        .on_scroll(move |event, _, _| {
            wheel(&scrolled, event.delta.pixel_delta(px(20.)).y);
        })
        .child(
            canvas(
                move |_, window, _| {
                    if drag.is_scrollbar_dragging() && at_end(&drag) && !drag.is_following_tail() {
                        drag.set_follow_mode(FollowMode::Tail);
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
}

/// Release or take up following for a wheel of `delta`, up where it is
/// positive.
pub(super) fn wheel(state: &ListState, delta: Pixels) {
    if delta > px(0.) && state.max_offset_for_scrollbar().y > px(0.) {
        state.set_follow_mode(FollowMode::Normal);
    } else if delta < px(0.) && at_end(state) && !state.is_following_tail() {
        state.set_follow_mode(FollowMode::Tail);
    }
}

fn at_end(state: &ListState) -> bool {
    state.max_offset_for_scrollbar().y + state.scroll_px_offset_for_scrollbar().y <= px(0.)
}

#[cfg(test)]
#[path = "../../../../tests/unit/transcript_follow.rs"]
mod tests;
