use cydonia_artifact::{
    film::{
        Film, LENGTHS, NewShot, Shot, ShotChange, Take,
        caption::NewCaption,
        media,
        sound::{Kind, LOUDEST, Sound},
    },
    project::Project as _,
    testing::Scratch,
    web::Viewport,
};

fn film(lengths: &[u32]) -> Film {
    let shots = lengths.iter().enumerate().map(|(ix, &length)| Shot {
        id: ix.to_string(),
        title: format!("Shot {ix}"),
        line: String::new(),
        length,
        take: Take {
            id: "1".into(),
            size: Viewport::WIDESCREEN,
            length,
            note: String::new(),
            revision: None,
        },
        next: None,
    });
    Film {
        shots: shots.collect(),
        ..Film::default()
    }
}

#[test]
fn a_time_is_in_the_shot_that_starts_at_or_before_it() {
    let film = film(&[1000, 500, 2000]);
    assert_eq!(film.length(), 3500);
    assert_eq!([0, 1, 2].map(|ix| film.start(ix)), [0, 1000, 1500]);
    let at = [0, 999, 1000, 1499, 1500, 3499, 3500, 9000].map(|at| film.shot_at(at).unwrap());
    assert_eq!(at, [0, 0, 1, 1, 2, 2, 2, 2]);
    assert_eq!(Film::default().shot_at(0), None);
}

#[test]
fn a_shot_is_changed_in_the_parts_named_and_moved() {
    let mut film = film(&[1000, 500, 2000]);
    film.size = Viewport::STORY;
    let longer = ShotChange {
        length: Some(700),
        ..ShotChange::default()
    };
    assert!(film.change("1", &longer));
    let shot = film.shot("1").unwrap();
    assert_eq!((shot.title.as_str(), shot.length), ("Shot 1", 700));
    assert_eq!(shot.take.size, Viewport::WIDESCREEN);
    let fitted = ShotChange {
        fitted: true,
        ..ShotChange::default()
    };
    assert!(film.change("1", &fitted));
    assert_eq!(film.shot("1").unwrap().take.size, Viewport::STORY);
    assert!(!film.change("gone", &longer));

    assert!(film.move_shot("0", 9));
    assert!(film.move_shot("2", 0));
    assert!(!film.move_shot("gone", 0));
    let order: Vec<_> = film.shots.iter().map(|shot| shot.id.as_str()).collect();
    assert_eq!(order, ["2", "1", "0"]);
}

#[test]
fn a_next_take_is_timed_apart_and_takes_the_shot_over_once_chosen() {
    let mut film = film(&[1000, 500]);
    let next = Take {
        id: "2".into(),
        note: "Slower".into(),
        ..film.shots[1].take.clone()
    };
    film.shots[1].next = Some(next);
    let timed = ShotChange {
        length: Some(900),
        timed: true,
        ..ShotChange::default()
    };
    assert!(film.change("1", &timed));
    assert_eq!(film.length(), 1500);
    assert_eq!(film.trying("1").unwrap().length(), 1900);
    assert!(film.trying("0").is_none());
    assert!(!film.choose("1", "gone", true));

    let mut kept = film.clone();
    assert!(kept.choose("1", "2", false));
    assert_eq!((kept.length(), kept.shots[1].take.id.as_str()), (1500, "1"));
    assert!(film.choose("1", "2", true));
    let shot = &film.shots[1];
    assert_eq!((shot.length, shot.take.id.as_str()), (900, "2"));
    assert!(shot.next.is_none() && shot.take.note.is_empty());
}

#[test]
fn captions_and_sounds_move_with_their_shot_and_are_cut_at_its_end() {
    let mut film = film(&[1000, 500]);
    let words = |start, end| NewCaption {
        start,
        end,
        words: "Ask".into(),
    };
    assert!(film.set_captions("1", &[words(100, 300), words(300, 900), words(500, 700)]));
    assert!(!film.set_captions("gone", &[]));
    let sound = |kind, shot: Option<&str>, end| Sound {
        id: format!("{kind:?}"),
        kind,
        file: "a.wav".into(),
        shot: shot.map(str::to_owned),
        start: 200,
        end,
        volume: 100,
        under_voice: None,
    };
    film.sounds = vec![
        sound(Kind::Voice, Some("1"), None),
        sound(Kind::Effect, Some("1"), Some(400)),
        sound(Kind::Music, None, None),
    ];
    let cues = |film: &Film| {
        film.captions
            .iter()
            .map(|held| film.cue(held))
            .collect::<Vec<_>>()
    };
    let plays = |film: &Film| film.soundtrack().map(|(_, on)| on).collect::<Vec<_>>();
    assert_eq!(cues(&film), [Some(1100..1300), Some(1300..1500), None]);
    assert_eq!(plays(&film), [1200..1500, 1200..1400, 200..1500]);

    film.move_shot("1", 0);
    assert_eq!(cues(&film), [Some(100..300), Some(300..500), None]);
    assert_eq!(plays(&film), [200..500, 200..400, 200..1500]);

    assert!(film.remove_shot("1"));
    assert!(film.captions.is_empty());
    assert_eq!(plays(&film).pop(), Some(200..1000));
}

#[test]
fn a_sound_outside_the_films_own_or_out_of_place_is_refused() {
    let music = Sound {
        id: String::new(),
        kind: Kind::Music,
        file: "a.wav".into(),
        shot: None,
        start: 0,
        end: None,
        volume: LOUDEST,
        under_voice: None,
    };
    assert!(music.clone().checked().is_ok());
    for file in ["", "..", "../a.wav", "/a.wav"] {
        let file = file.to_owned();
        assert!(
            Sound {
                file,
                ..music.clone()
            }
            .checked()
            .is_err()
        );
    }
    let shot = Some("1".to_owned());
    assert!(
        Sound {
            shot,
            ..music.clone()
        }
        .checked()
        .is_err()
    );
    let kind = Kind::Voice;
    assert!(
        Sound {
            kind,
            ..music.clone()
        }
        .checked()
        .is_err()
    );
    let volume = LOUDEST + 1;
    assert!(
        Sound {
            volume,
            ..music.clone()
        }
        .checked()
        .is_err()
    );
    let end = Some(0);
    assert!(Sound { end, ..music }.checked().is_err());
}

#[test]
fn a_shot_with_no_title_or_a_length_out_of_range_is_refused() {
    let shot = |title: &str, length| {
        NewShot {
            title: title.into(),
            line: " Why ".into(),
            length,
        }
        .checked()
    };
    assert_eq!(shot(" Claim ", LENGTHS.0).unwrap().title, "Claim");
    assert!(shot("Claim", LENGTHS.1).is_ok());
    assert!(shot("  ", 1000).is_err());
    assert!(shot("Claim", LENGTHS.0 - 1).is_err());
    assert!(shot("Claim", LENGTHS.1 + 1).is_err());
}

#[test]
fn a_film_is_saved_and_read_back_and_a_stale_save_refused() {
    let scratch = Scratch::new("film-saved");
    let store = scratch.store();
    let mut made = store.create_film("Launch").unwrap();
    let mut stale = made.clone();
    made.shots = film(&[1000]).shots;
    made.size = Viewport::SQUARE;
    store.save_film(&mut made).unwrap();

    let read = store.film(&made.id).unwrap();
    assert_eq!(read.shots, made.shots);
    assert_eq!((read.size, read.number), (Viewport::SQUARE, made.number));
    assert!(store.save_film(&mut stale).is_err());

    store.remove_film(&made.id).unwrap();
    assert!(store.films().is_empty());
}

/// A dropped file is copied in under its own name, or one after it where
/// another file has that, and the same file twice is there once.
#[test]
fn a_file_taken_into_a_film_replaces_none() {
    let scratch = Scratch::new("film-files");
    let store = scratch.store();
    let film = store.create_film("Launch").unwrap();
    let from = scratch.path().join("Downloads");
    std::fs::create_dir_all(from.join("later")).unwrap();
    let first = from.join("Demo.MP4");
    let second = from.join("later/Demo.MP4");
    let notes = from.join("notes.pdf");
    std::fs::write(&first, "first").unwrap();
    std::fs::write(&second, "other").unwrap();
    std::fs::write(&notes, "no").unwrap();

    let take = |path| store.add_film_file(&film.id, path);
    assert_eq!(take(&first).unwrap(), "Demo.MP4");
    assert_eq!(take(&second).unwrap(), "Demo 2.MP4");
    assert_eq!(take(&second).unwrap(), "Demo 2.MP4");
    assert_eq!(take(&first).unwrap(), "Demo.MP4");
    assert!(take(&notes).is_err());
    assert!(take(&from).is_err());
    let media = store.film_dir(&film.id).unwrap().join(media::DIR);
    assert_eq!(std::fs::read(media.join("Demo.MP4")).unwrap(), b"first");
    assert_eq!(std::fs::read(media.join("Demo 2.MP4")).unwrap(), b"other");
    assert_eq!(std::fs::read_dir(media).unwrap().count(), 2);
}

/// A file is in each shot that holds the same bytes, whatever the copy is
/// called, and no longer once the copy is changed.
#[test]
fn a_file_is_in_the_shots_that_hold_a_copy() {
    let scratch = Scratch::new("film-copies");
    let store = scratch.store();
    let mut made = store.create_film("Launch").unwrap();
    made.shots = film(&[1000, 1000]).shots;
    store.save_film(&mut made).unwrap();
    let from = scratch.path().join("logo.png");
    std::fs::write(&from, "logo").unwrap();
    store.add_film_file(&made.id, &from).unwrap();
    let copy = store
        .film_dir(&made.id)
        .unwrap()
        .join(made.shots[1].dir())
        .join("img/mark.png");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(&from, &copy).unwrap();

    store.load_film_revisions(&mut made);
    let logo = made.file("logo.png").unwrap();
    assert_eq!(logo.kind, media::Kind::Picture);
    assert_eq!(logo.shots, ["1"]);

    std::fs::write(&copy, "Logo").unwrap();
    store.load_film_revisions(&mut made);
    assert!(made.file("logo.png").unwrap().shots.is_empty());
}
