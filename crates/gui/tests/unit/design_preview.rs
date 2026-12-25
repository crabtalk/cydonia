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
fn a_picture_respects_the_image_budget_for_tall_artboards() {
    let widths = Widths {
        viewport: Viewport::DESKTOP,
        height: 16_000,
    };
    assert_eq!(widths.drawn(1., 2.), 737);
    assert_eq!(widths.kept(), 737);
}
