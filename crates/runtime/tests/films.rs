use artifact::{
    film::{
        Film, INDEX, NewShot,
        sound::{self, Sound},
    },
    project::Project as _,
    testing::Scratch,
    web::Viewport,
};
use cydonia_runtime::Runtime;
use protocol::{film::Event, films::Handler as _, projects::Handler as _};

fn held(runtime: &mut Runtime, scratch: &Scratch, id: &str) -> Film {
    runtime
        .films()
        .read(scratch.path().to_path_buf(), id.into())
        .expect("held")
        .into()
}

fn shot(title: &str) -> NewShot {
    NewShot {
        title: title.into(),
        line: String::new(),
        length: 2000,
    }
}

/// A shot's directory is there as soon as it is added, its revision is read
/// once its page is written, and removing it takes the directory too.
#[test]
fn a_shot_is_added_with_its_directory_and_removed_with_it() {
    let scratch = Scratch::new("films");
    let mut runtime = Runtime::load();
    let path = scratch.path().to_path_buf();
    runtime.open_project(path.clone());
    let made = runtime
        .films()
        .create(path.clone(), "Launch".into())
        .unwrap();
    runtime.take();
    let shot = runtime
        .films()
        .add_shot(path.clone(), made.id.clone(), shot("Claim"), None)
        .unwrap();
    let events = runtime.take().films;
    assert!(matches!(events.as_slice(), [Event::Changed { .. }]));
    let dir = scratch.store().film_dir(&made.id).unwrap().join(shot.dir());
    assert!(dir.is_dir());

    std::fs::write(dir.join(INDEX), "<h1>Claim</h1>").unwrap();
    assert!(
        runtime
            .films()
            .load_revisions(path.clone(), made.id.clone())
    );
    let read = held(&mut runtime, &scratch, &made.id);
    assert!(read.revisions_loaded);
    assert!(read.shots[0].take.revision.is_some());

    runtime
        .films()
        .remove_shot(path.clone(), made.id.clone(), shot.id.clone())
        .unwrap();
    runtime.settle_writes();
    assert!(!dir.exists());
    assert!(scratch.store().film(&made.id).unwrap().shots.is_empty());
    assert!(
        runtime
            .films()
            .remove_shot(path, made.id.clone(), shot.id)
            .is_err()
    );
}

/// A file goes with the sounds that play it. A shot's copy of one stays, and
/// what the film does not list is refused.
#[test]
fn a_file_removed_goes_with_the_sounds_that_play_it() {
    let scratch = Scratch::new("films");
    let mut runtime = Runtime::load();
    let path = scratch.path().to_path_buf();
    runtime.open_project(path.clone());
    let mut films = runtime.films();
    let film = films.create(path.clone(), "Launch".into()).unwrap().id;
    let shot = films
        .add_shot(path.clone(), film.clone(), shot("Claim"), None)
        .unwrap();
    let dir = scratch.store().film_dir(&film).unwrap();
    let (demo, copy) = (dir.join("media/demo.png"), dir.join(shot.dir()));
    std::fs::create_dir_all(dir.join("media")).unwrap();
    std::fs::write(&demo, "demo").unwrap();
    std::fs::write(copy.join("demo.png"), "demo").unwrap();
    for name in ["hum.wav", "voice.wav"] {
        std::fs::write(dir.join("sounds").join(name), name).unwrap();
        let sound = Sound {
            id: String::new(),
            kind: sound::Kind::Music,
            file: name.into(),
            shot: None,
            start: 0,
            end: None,
            volume: 100,
            under_voice: None,
        };
        films.add_sound(path.clone(), film.clone(), sound).unwrap();
    }
    assert!(films.load_revisions(path.clone(), film.clone()));

    for name in ["demo.png", "hum.wav"] {
        films
            .remove_file(path.clone(), film.clone(), name.into())
            .unwrap();
    }
    for name in ["demo.png", "../film.toml"] {
        let refused = films.remove_file(path.clone(), film.clone(), name.into());
        assert!(refused.is_err());
    }
    drop(films);
    runtime.settle_writes();
    assert!(!demo.exists() && !dir.join("sounds/hum.wav").exists());
    assert!(copy.join("demo.png").exists() && dir.join("sounds/voice.wav").exists());
    let left = held(&mut runtime, &scratch, &film);
    let files: Vec<_> = left.files.iter().map(|file| &file.name).collect();
    assert_eq!(files, ["voice.wav"]);
    let saved = scratch.store().film(&film).unwrap().sounds;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].file, "voice.wav");
}

/// The take not chosen goes with its files.
#[test]
fn a_chosen_take_is_the_only_one_left() {
    let scratch = Scratch::new("films");
    let path = scratch.path().to_path_buf();
    let mut runtime = Runtime::load();
    runtime.open_project(path.clone());
    let mut films = runtime.films();
    let made = films.create(path.clone(), "Launch".into()).unwrap().id;
    let first = films
        .add_shot(path.clone(), made.clone(), shot("Claim"), None)
        .unwrap();
    drop(films);
    let choose = |runtime: &mut Runtime, new| {
        let mut films = runtime.films();
        let held = films
            .remake_shot(path.clone(), made.clone(), first.id.clone())
            .unwrap();
        let next = held.next.unwrap().id;
        films
            .choose_take(
                path.clone(),
                made.clone(),
                first.id.clone(),
                next.clone(),
                new,
            )
            .unwrap();
        let again = (path.clone(), made.clone(), first.id.clone(), next.clone());
        assert!(
            films
                .choose_take(again.0, again.1, again.2, again.3, new)
                .is_err()
        );
        drop(films);
        runtime.settle_writes();
        let dir = scratch.store().film_dir(&made).unwrap().join(&first.id);
        let left: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        (next, left)
    };
    let (_, left) = choose(&mut runtime, false);
    assert_eq!(left, std::slice::from_ref(&first.take.id));
    let (new, left) = choose(&mut runtime, true);
    assert_eq!(left, std::slice::from_ref(&new));
    assert_eq!(held(&mut runtime, &scratch, &made).shots[0].take.id, new);
}

/// A write over another writer's is made again on the film as disk holds it.
#[test]
fn a_write_keeps_what_another_writer_saved() {
    let scratch = Scratch::new("films");
    let path = scratch.path().to_path_buf();
    let mut runtime = Runtime::load();
    runtime.open_project(path.clone());
    let made = runtime
        .films()
        .create(path.clone(), "Launch".into())
        .unwrap();
    runtime.settle_writes();
    let other = scratch.store();
    let mut theirs = other.film(&made.id).unwrap();
    theirs.title = "Theirs".into();
    other.save_film(&mut theirs).unwrap();

    assert!(
        runtime
            .films()
            .set_size(path.clone(), made.id.clone(), Viewport::STORY)
    );
    runtime.settle_writes();
    let on_disk = other.film(&made.id).unwrap();
    assert_eq!(
        (on_disk.title.as_str(), on_disk.size),
        ("Theirs", Viewport::STORY)
    );
    assert_eq!(held(&mut runtime, &scratch, &made.id).title, "Theirs");
}
