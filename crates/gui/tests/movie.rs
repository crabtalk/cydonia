//! MP4s written with the system's encoder.
#![cfg(target_os = "macos")]

use artifact::testing::Scratch;
use bezel::gpui::RenderImage;
use cydonia_gui::model::movie::Movie;
use futures::executor::block_on;
use image::{Frame, RgbaImage};
use std::{fs, sync::Arc, thread, time::Duration};

fn picture(width: u32, height: u32) -> Arc<RenderImage> {
    let pixels = RgbaImage::from_pixel(width, height, image::Rgba([40, 90, 200, 255]));
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

#[test]
fn a_finished_movie_takes_its_place_and_an_unfinished_one_leaves_what_was_there() {
    let dir = Scratch::new("movie");
    let to = dir.path().join("film.mp4");
    fs::write(&to, "before").unwrap();

    block_on(async {
        let mut movie = Movie::start(to.clone(), (64, 48));
        movie.picture(picture(64, 48)).await.unwrap();
        drop(movie);
        let mut wrong = Movie::start(to.clone(), (64, 48));
        let _ = wrong.picture(picture(32, 48)).await;
        assert!(wrong.finish().await.is_err());
    });
    assert_eq!(fs::read(&to).unwrap(), b"before");

    block_on(async {
        let mut movie = Movie::start(to.clone(), (64, 48));
        for _ in 0..3 {
            movie.picture(picture(64, 48)).await.unwrap();
        }
        movie.finish().await.unwrap();
    });
    assert_eq!(&fs::read(&to).unwrap()[4..8], b"ftyp");
    // A cancelled movie clears up on its own thread.
    let settled = (0..100).any(|_| {
        thread::sleep(Duration::from_millis(20));
        fs::read_dir(dir.path()).unwrap().count() == 1
    });
    assert!(settled);
}
