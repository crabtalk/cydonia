//! MP4s written with the system's encoder.
#![cfg(any(target_os = "macos", windows))]

use artifact::testing::Scratch;
use bezel::gpui::RenderImage;
use cydonia_gui::model::movie::{Movie, RATE, SAMPLES};
use futures::executor::block_on;
use image::{Frame, RgbaImage};
use std::{fs, path::Path, sync::Arc, thread, time::Duration};

fn picture(width: u32, height: u32) -> Arc<RenderImage> {
    let pixels = RgbaImage::from_pixel(width, height, image::Rgba([40, 90, 200, 255]));
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

/// Whether the movie at `path` has a sound track.
fn sounds(path: &Path) -> bool {
    let bytes = fs::read(path).unwrap();
    bytes.windows(4).any(|kind| kind == b"soun")
}

#[test]
fn a_sounding_movie_holds_all_the_sound_it_was_given() {
    let dir = Scratch::new("movie-sound");
    let to = dir.path().join("film.mp4");
    block_on(async {
        // More than the encoder takes before it has the pictures.
        let mut movie = Movie::start(to.clone(), (64, 48), Some(20 * SAMPLES));
        let second = vec![0; SAMPLES as usize * 2];
        movie.sound(second.repeat(20)).await.unwrap();
        for _ in 0..20 * RATE {
            movie.picture(picture(64, 48)).await.unwrap();
        }
        movie.finish().await.unwrap();
    });
    assert!(sounds(&to));
}

#[test]
fn a_finished_movie_takes_its_place_and_an_unfinished_one_leaves_what_was_there() {
    let dir = Scratch::new("movie");
    let to = dir.path().join("film.mp4");
    fs::write(&to, "before").unwrap();

    block_on(async {
        let mut movie = Movie::start(to.clone(), (64, 48), None);
        movie.picture(picture(64, 48)).await.unwrap();
        drop(movie);
        let mut wrong = Movie::start(to.clone(), (64, 48), None);
        let _ = wrong.picture(picture(32, 48)).await;
        assert!(wrong.finish().await.is_err());
    });
    assert_eq!(fs::read(&to).unwrap(), b"before");

    block_on(async {
        let mut movie = Movie::start(to.clone(), (64, 48), None);
        for _ in 0..3 {
            movie.picture(picture(64, 48)).await.unwrap();
        }
        movie.finish().await.unwrap();
    });
    assert_eq!(&fs::read(&to).unwrap()[4..8], b"ftyp");
    assert!(!sounds(&to));
    // A cancelled movie clears up on its own thread.
    let settled = (0..100).any(|_| {
        thread::sleep(Duration::from_millis(20));
        fs::read_dir(dir.path()).unwrap().count() == 1
    });
    assert!(settled);
}
