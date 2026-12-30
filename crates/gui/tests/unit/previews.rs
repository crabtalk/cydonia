//! The pictures kept of rendered pages: found again by a later run, one per
//! page and viewport, held to their cap.

use super::{Previews, Saved, Slot, WIDTH, read, write};
use artifact::web::Viewport;
use bezel::gpui::RenderImage;
use image::{Frame, Rgba, RgbaImage};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};

const BLUE: [u8; 4] = [255, 0, 0, 255];

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("previews-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn saved(revision: &str) -> Saved {
    Saved {
        revision: revision.into(),
        height: 1600,
        length: None,
    }
}

fn picture(width: u32, height: u32) -> RenderImage {
    let pixels = RgbaImage::from_pixel(width, height, Rgba(BLUE));
    RenderImage::new(vec![Frame::new(pixels)])
}

fn keep(previews: &mut Previews, slot: &Slot, revision: &str, pinned: &HashSet<Slot>) -> PathBuf {
    let path = previews.path(slot, &saved(revision));
    write(&path, &picture(4, 4)).unwrap();
    previews.add(slot.clone(), saved(revision), 4, pinned);
    std::thread::sleep(Duration::from_millis(5));
    path
}

#[test]
fn a_picture_is_found_by_a_later_run_with_its_revision_height_and_colours() {
    let scratch = Scratch::new("found");
    let page = Path::new("/project/1/index.html");
    let slot = Slot::new(page, Viewport::DESKTOP);
    let mut previews = Previews::new(scratch.0.clone(), 1 << 20);
    let old = keep(&mut previews, &slot, "a", &HashSet::new());
    let path = previews.path(&slot, &saved("b"));
    write(&path, &picture(WIDTH * 2, 100)).unwrap();
    previews.add(slot.clone(), saved("b"), 4, &HashSet::new());
    assert!(!old.exists(), "the page's earlier picture is replaced");

    let mut later = Previews::new(scratch.0.clone(), 1 << 20);
    later.load();
    assert_eq!(later.saved(&slot), Some(&saved("b")));
    assert_eq!(later.saved(&Slot::new(page, Viewport::PHONE)), None);

    let whole = read(&path, u32::MAX).unwrap();
    assert_eq!((whole.size(0).width.0, whole.size(0).height.0), (960, 50));
    let small = read(&path, 256).unwrap();
    assert_eq!(small.size(0).width.0, 256);
    assert_eq!(small.as_bytes(0).unwrap()[..4], BLUE);
}

#[test]
fn past_the_cap_the_least_recently_used_unpinned_picture_goes() {
    let scratch = Scratch::new("cap");
    let mut previews = Previews::new(scratch.0.clone(), 8);
    let [a, b, c] = ["a", "b", "c"].map(|name| Slot::new(Path::new(name), Viewport::DESKTOP));
    let pinned = HashSet::from([a.clone()]);
    keep(&mut previews, &a, "1", &pinned);
    let gone = keep(&mut previews, &b, "1", &pinned);
    keep(&mut previews, &c, "1", &pinned);
    let held = [&a, &b, &c].map(|slot| previews.saved(slot).is_some());
    assert_eq!(held, [true, false, true]);
    assert!(!gone.exists());
}
