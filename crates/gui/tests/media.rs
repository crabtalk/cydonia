//! Pictures a message carries: kept by their bytes, written as a line, read
//! back out, and scaled for the agent.

use artifact::testing::Scratch;
use cydonia_gui::model::media::{line, store};
use runtime::attachment::attached;
use std::path::PathBuf;

/// A project path is free to hold a space, and the line still reads back as
/// the picture it was written for.
#[test]
fn a_line_reads_back_as_its_picture() {
    let path = PathBuf::from("/Users/me/My Project/.cydonia/assets/media-1.png");
    let text = format!("look at this\n\n{}", line(&path));
    assert_eq!(attached(&text), vec![path]);
}

/// The same bytes kept twice are the one file.
#[test]
fn the_same_bytes_are_one_file() {
    let scratch = Scratch::new("store");
    let dir = scratch.path().join("project");
    let first = store(&dir, b"picture", "png").expect("kept");
    let second = store(&dir, b"picture", "png").expect("kept again");
    assert_eq!(first, second);
    assert_eq!(std::fs::read_dir(&dir).expect("the directory").count(), 1);
}

#[test]
fn detached_images_round_trip_without_duplication() {
    use runtime::attachment::detach;
    let source = "**Look** at this\n\n![](</tmp/first image.png>)\n\n![](</tmp/second.png>)";
    let (text, images) = detach(source);
    assert_eq!(text, "**Look** at this");
    assert_eq!(
        images,
        [
            PathBuf::from("/tmp/first image.png"),
            PathBuf::from("/tmp/second.png")
        ]
    );
    assert!(attached(&text).is_empty());
    let resent = std::iter::once(text)
        .chain(images.iter().map(|path| line(path)))
        .collect::<Vec<_>>()
        .join("\n\n");
    assert_eq!(attached(&resent), images);

    let remote = "![](https://example.com/picture.png)";
    assert_eq!(detach(remote), (remote.to_owned(), vec![]));
    let plain = "keep  spacing\nunchanged";
    assert_eq!(detach(plain), (plain.to_owned(), vec![]));
}
