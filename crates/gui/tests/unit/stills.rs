use super::{Key, Still, Stills};
use crate::model::project::Machine;
use bezel::gpui::{self, RenderImage, TestAppContext, px, size};
use image::{Frame, RgbaImage};
use std::sync::Arc;

fn key(call: &str) -> Key {
    Key {
        machine: Machine::Local,
        call: call.into(),
    }
}

/// A picture of `side * side * 4` bytes.
fn still(side: u32) -> Still {
    let pixels = RgbaImage::new(side, side);
    Still {
        image: Arc::new(RenderImage::new(vec![Frame::new(pixels)])),
        size: size(px(side as f32), px(side as f32)),
        dark: false,
    }
}

#[gpui::test]
fn past_the_cap_the_picture_used_longest_ago_goes(cx: &mut TestAppContext) {
    cx.update(|cx| {
        // Room for two of 400 bytes.
        cx.set_global(Stills {
            held: Vec::new(),
            cap: 900,
        });
        Stills::keep(key("one"), still(10), cx);
        Stills::keep(key("two"), still(10), cx);
        assert!(Stills::of(&key("one"), cx).is_some());
        Stills::keep(key("three"), still(10), cx);
        let held = ["one", "two", "three"].map(|call| Stills::of(&key(call), cx).is_some());
        assert_eq!(held, [true, false, true]);

        Stills::keep(key("one"), still(100), cx);
        let held = ["one", "three"].map(|call| Stills::of(&key(call), cx).is_some());
        assert_eq!(held, [false, true], "one over the cap alone is not held");
    });
}
