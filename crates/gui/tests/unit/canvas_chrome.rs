use crate::view::canvas::chrome::Chrome;
use bezel::{
    gpui,
    gpui::{AppContext as _, TestAppContext, WeakEntity},
};
use canvas::{Canvas, CanvasView, layout};
use std::{cell::Cell, rc::Rc};

#[gpui::test]
fn toolbar_observes_read_only_changes_without_camera_notifications(cx: &mut TestAppContext) {
    let surface = cx.new(|cx| CanvasView::new(Canvas::default(), layout::FREE, cx));
    let chrome = cx.new(|cx| Chrome::new(WeakEntity::new_invalid(), &surface, cx));
    let notifications = Rc::new(Cell::new(0));
    let _watch = cx.update(|cx| {
        cx.observe(&chrome, {
            let notifications = notifications.clone();
            move |_, _| notifications.set(notifications.get() + 1)
        })
    });
    surface.update(cx, |surface, cx| {
        surface.update_editor(cx, |editor| editor.pan_by(10., 20.))
    });
    assert_eq!(notifications.get(), 0);
    surface.update(cx, |surface, cx| {
        surface.update_editor(cx, |editor| {
            let mut options = editor.options();
            options.read_only = true;
            editor.set_options(options);
        })
    });
    assert_eq!(notifications.get(), 1);
}

#[test]
fn tool_keys_reach_the_canvas_and_yield_to_whatever_is_typed_in() {
    use crate::view::canvas::bindings;
    use bezel::{
        gpui::{KeyContext, Keymap, Keystroke},
        ui::input::KEY_CONTEXT,
    };

    let keymap = Keymap::new(bindings());
    let canvas = KeyContext::parse(canvas::CONTEXT).unwrap();
    for key in ["v", "h", "n", "r", "a", "t", "f"] {
        let input = [Keystroke::parse(key).unwrap()];
        assert_eq!(
            keymap
                .bindings_for_input(&input, std::slice::from_ref(&canvas))
                .0
                .len(),
            1,
            "{key}"
        );
        for typing in [
            "BezelEditor",
            "BezelCanvasField",
            "BezelCanvasText",
            KEY_CONTEXT,
        ] {
            let typing = KeyContext::parse(typing).unwrap();
            assert!(
                keymap
                    .bindings_for_input(&input, &[canvas.clone(), typing])
                    .0
                    .is_empty(),
                "{key}"
            );
        }
    }
}
