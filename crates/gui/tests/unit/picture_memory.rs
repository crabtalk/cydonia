use super::*;
use artifact::testing::Scratch;
use bezel::gpui::{self, TestAppContext};
use std::path::Path;

fn draw(path: &Path, decoded: &Entity<Decoded>, cx: &mut TestAppContext) {
    let resource = Resource::Path(path.into());
    cx.update(|cx| {
        cx.fetch_asset::<ImgResourceLoader>(&resource);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let image = cx
            .fetch_asset::<ImgResourceLoader>(&resource)
            .unwrap()
            .unwrap();
        decoded.update(cx, |decoded, cx| decoded.drew(&resource, &image, cx));
    });
}

fn held(path: &Path, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.has_asset::<ImgResourceLoader>(&Resource::Path(path.into())))
}

#[gpui::test]
fn past_the_limit_the_picture_drawn_longest_ago_is_dropped(cx: &mut TestAppContext) {
    let scratch = Scratch::new("picture-memory");
    let paths = ["one.png", "two.png", "three.png"].map(|name| scratch.path().join(name));
    for path in &paths {
        image::RgbaImage::new(10, 10).save(path).unwrap();
    }
    let [one, two, three] = &paths;
    // Room for two of 400 bytes.
    let decoded = cx.new(|_| Decoded::new(900));
    let later = |cx: &mut TestAppContext| cx.executor().advance_clock(FRESH * 2);
    draw(one, &decoded, cx);
    later(cx);
    draw(two, &decoded, cx);
    later(cx);
    draw(one, &decoded, cx);
    later(cx);
    draw(three, &decoded, cx);
    assert_eq!(
        [one, two, three].map(|path| held(path, cx)),
        [true, false, true]
    );
}

#[gpui::test]
fn pictures_drawn_together_are_all_kept(cx: &mut TestAppContext) {
    let scratch = Scratch::new("picture-memory-together");
    let paths = ["one.png", "two.png"].map(|name| scratch.path().join(name));
    let decoded = cx.new(|_| Decoded::new(500));
    for path in &paths {
        image::RgbaImage::new(10, 10).save(path).unwrap();
        draw(path, &decoded, cx);
    }
    assert!(paths.iter().all(|path| held(path, cx)));
}
