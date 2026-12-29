use cydonia_artifact::{
    film::{Film, LENGTHS, NewShot, Shot, ShotChange, Take},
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
