use crate::view::design::preview::Widths;
use artifact::web::Viewport;

#[test]
fn a_picture_follows_zoom_and_display_scale_without_upsampling() {
    let widths = Widths {
        viewport: Viewport::DESKTOP,
        height: 1600,
    };
    assert_eq!(widths.drawn(0.25, 2.), 768);
    assert_eq!(widths.drawn(1., 1.), 1440);
    assert_eq!(widths.drawn(1., 2.), 2880);
    assert_eq!(widths.drawn(2., 2.), 2880);
}

#[test]
fn past_the_kept_width_a_picture_doubles() {
    let slide = Widths {
        viewport: Viewport::WIDESCREEN,
        height: 1080,
    };
    assert_eq!(slide.drawn(0.25, 2.), slide.kept());
    assert_eq!(slide.drawn(0.26, 2.), 1920);
    assert_eq!(slide.drawn(0.5, 2.), 1920);
    assert_eq!(slide.drawn(0.51, 2.), 3840);
    let phone = Widths {
        viewport: Viewport::PHONE,
        height: 844,
    };
    assert_eq!(phone.drawn(0.5, 2.), phone.kept());
}

#[test]
fn a_picture_respects_the_image_budget_for_tall_artboards() {
    let widths = Widths {
        viewport: Viewport::DESKTOP,
        height: 16_000,
    };
    assert_eq!(widths.drawn(1., 2.), 737);
    assert_eq!(widths.kept(), 737);
}
