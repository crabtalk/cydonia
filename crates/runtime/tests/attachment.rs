//! Pictures a message carries, as they go to the agent.

use artifact::testing::Scratch;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cydonia_runtime::attachment::{LONG_EDGE, attached, encode};

/// Only local pictures go to the agent; a URL stays text.
#[test]
fn a_url_is_not_attached() {
    assert!(attached("![](https://example.com/a.png)\n\nplain words").is_empty());
}

/// A picture past the long edge is scaled down on the way to the agent.
#[test]
fn a_large_picture_is_scaled_down() {
    let scratch = Scratch::new("encode");
    let path = scratch.path().join("wide.png");
    image::RgbImage::new(LONG_EDGE * 2, 100)
        .save(&path)
        .expect("written");
    let (data, mime) = encode(&path).expect("encoded");
    assert_eq!(mime, "image/png");
    let bytes = STANDARD.decode(data).expect("base64");
    let picture = image::load_from_memory(&bytes).expect("decoded");
    assert_eq!(picture.width(), LONG_EDGE);
}
