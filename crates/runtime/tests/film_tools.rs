use mcp::testing::structured;
use serde_json::{Value, json};

fn shots(film: &Value, field: &str) -> Vec<Value> {
    let shots = film["shots"].as_array().unwrap();
    shots.iter().map(|shot| shot[field].clone()).collect()
}

/// An agent makes a film, orders and times its shots, and is told where each
/// page goes and when it starts.
#[test]
fn a_film_is_made_shot_by_shot() {
    let scratch = crate::common::Scratch::new("film-tools");
    let server = scratch.server();
    let root = scratch.path();
    let call = |tool: &str, args: Value| structured(server.call(tool, args, Some(root)));
    let film = call("film_add", json!({"title": "Launch", "size": "square"}));
    let named = format!("#{}", film["number"]);
    assert_eq!(
        (&film["width"], &film["height"]),
        (&json!(1080), &json!(1080))
    );

    let add = |title: &str, seconds: f64| {
        call(
            "film_add_shot",
            json!({"film": named, "title": title, "line": "Why", "seconds": seconds}),
        );
    };
    add("Claim", 4.);
    add("Proof", 2.5);
    let read = call("film_read", json!({"film": named}));
    assert_eq!(shots(&read, "title"), ["Claim", "Proof"]);
    assert_eq!(shots(&read, "starts"), [json!(0.), json!(4.)]);
    let page = root.join(read["shots"][0]["path"].as_str().unwrap());
    assert!(page.parent().unwrap().is_dir());

    let ids = shots(&read, "id");
    let moved = call(
        "film_move_shot",
        json!({"film": named, "shot": ids[1], "place": 1}),
    );
    assert_eq!(shots(&moved, "title"), ["Proof", "Claim"]);
    assert_eq!(shots(&moved, "starts"), [json!(0.), json!(2.5)]);

    call("film_set_size", json!({"film": named, "size": "story"}));
    let fitted = call(
        "film_change_shot",
        json!({"film": named, "shot": ids[0], "seconds": 3, "fitted": true}),
    );
    assert_eq!(shots(&fitted, "fitted"), [json!(false), json!(true)]);
    assert_eq!(fitted["seconds"], json!(5.5));

    let left = call("film_remove_shot", json!({"film": named, "shot": ids[0]}));
    assert_eq!(shots(&left, "title"), ["Proof"]);
    assert!(!page.exists() && !page.parent().unwrap().exists());
}

/// A shot is made again beside the one that plays, which stays until the
/// user chooses.
#[test]
fn a_shot_made_again_waits_for_a_choice() {
    let scratch = crate::common::Scratch::new("film-takes");
    let server = scratch.server();
    let root = scratch.path();
    let call = |tool: &str, args: Value| structured(server.call(tool, args, Some(root)));
    let film = call("film_add", json!({"title": "Launch"}));
    let named = format!("#{}", film["number"]);
    let shot = call(
        "film_add_shot",
        json!({"film": named, "title": "Cards", "seconds": 2}),
    );
    let page = root.join(shot["path"].as_str().unwrap());
    std::fs::write(&page, "fast").unwrap();
    let args = json!({"film": named, "shot": shot["id"]});
    let offer = json!({"film": named, "shot": shot["id"], "note": "Slower"});
    assert!(
        server
            .call("film_offer_take", offer.clone(), Some(root))
            .is_err()
    );

    let remade = call("film_remake_shot", args.clone());
    let new = root.join(remade["new_take"]["path"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(&new).unwrap(), "fast");
    assert_ne!(new, page);
    let timed = call(
        "film_change_shot",
        json!({"film": named, "shot": shot["id"], "seconds": 5}),
    );
    assert_eq!(timed["seconds"], json!(2.));
    assert_eq!(timed["shots"][0]["new_take"]["seconds"], json!(5.));
    let offered = call("film_offer_take", offer);
    assert_eq!(offered["new_take"]["offered"], "Slower");
    let again = call("film_remake_shot", args);
    assert_eq!(again["new_take"]["path"], remade["new_take"]["path"]);
    assert_eq!(again["new_take"]["offered"], "");
}

/// An agent gives a shot its captions and a voice, and the film music, from
/// files it has put in the film's sounds.
#[test]
fn a_film_is_given_captions_and_sounds() {
    let scratch = crate::common::Scratch::new("film-sounds");
    let server = scratch.server();
    let root = scratch.path();
    let call = |tool: &str, args: Value| structured(server.call(tool, args, Some(root)));
    let film = call("film_add", json!({"title": "Launch"}));
    let named = format!("#{}", film["number"]);
    let shot = call(
        "film_add_shot",
        json!({"film": named, "title": "Cards", "seconds": 4}),
    );
    let said = call(
        "film_set_captions",
        json!({"film": named, "shot": shot["id"], "captions": [{"words": "Ask", "start": 0.5, "end": 2}]}),
    );
    assert_eq!(
        said["captions"],
        json!([{"words": "Ask", "start": 0.5, "end": 2.}])
    );

    let voice = json!({"film": named, "kind": "voice", "file": "a.wav", "shot": shot["id"], "start": 1, "seconds": 2});
    assert!(
        server
            .call("film_add_sound", voice.clone(), Some(root))
            .is_err()
    );
    let read = call("film_read", json!({"film": named}));
    let sounds = root.join(read["sounds_path"].as_str().unwrap());
    std::fs::write(sounds.join("a.wav"), "RIFF").unwrap();
    let added = call("film_add_sound", voice);
    let id = &added["sounds"][0]["id"];
    let moved = call(
        "film_change_sound",
        json!({"film": named, "sound": id, "start": 0.5, "volume": 80}),
    );
    let sound = &moved["sounds"][0];
    assert_eq!(
        [&sound["start"], &sound["seconds"], &sound["volume"]],
        [&json!(0.5), &json!(2.), &json!(80)]
    );
    let music = json!({"film": named, "kind": "music", "file": "a.wav", "shot": shot["id"]});
    assert!(server.call("film_add_sound", music, Some(root)).is_err());

    let left = call("film_remove_sound", json!({"film": named, "sound": id}));
    assert_eq!(left["sounds"], json!([]));
    assert!(sounds.join("a.wav").exists());
}

/// A copy at another size has files of its own, without the takes nobody
/// chose, and changes apart from the first.
#[test]
fn a_film_copied_at_another_size_leaves_the_first_alone() {
    let scratch = crate::common::Scratch::new("film-copy");
    let server = scratch.server();
    let root = scratch.path();
    let call = |tool: &str, args: Value| structured(server.call(tool, args, Some(root)));
    let film = call("film_add", json!({"title": "Launch"}));
    let named = format!("#{}", film["number"]);
    let shot = call(
        "film_add_shot",
        json!({"film": named, "title": "Cards", "seconds": 4}),
    );
    let page = root.join(shot["path"].as_str().unwrap());
    std::fs::write(&page, "wide").unwrap();
    call(
        "film_set_captions",
        json!({"film": named, "shot": shot["id"], "captions": [{"words": "Ask", "start": 0, "end": 2}]}),
    );
    let sounds = root.join(film["sounds_path"].as_str().unwrap());
    std::fs::write(sounds.join("a.wav"), "RIFF").unwrap();
    let sound = call(
        "film_add_sound",
        json!({"film": named, "kind": "music", "file": "a.wav"}),
    )["sounds"][0]["id"]
        .clone();
    let logo = root.join("logo.png");
    std::fs::write(&logo, "logo").unwrap();
    std::fs::copy(&logo, page.with_file_name("mark.png")).unwrap();
    scratch
        .store()
        .add_film_file(film["id"].as_str().unwrap(), &logo)
        .unwrap();
    call(
        "film_remake_shot",
        json!({"film": named, "shot": shot["id"]}),
    );
    let first = call("film_read", json!({"film": named}));

    let copy = call(
        "film_copy",
        json!({"film": named, "title": "Launch, phone", "size": "story"}),
    );
    assert_ne!(copy["number"], film["number"]);
    assert_eq!([&copy["width"], &copy["height"]], [1080, 1920]);
    let made = &copy["shots"][0];
    assert_eq!(made["fitted"], json!(false));
    assert!(made.get("new_take").is_none());
    let own = root.join(made["path"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "wide");
    let heard = root.join(copy["sounds_path"].as_str().unwrap());
    assert!(heard.join("a.wav").exists());
    let kept: Vec<_> = copy["files"].as_array().unwrap().iter().collect();
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0]["sounds"], json!([sound]));
    assert_eq!(kept[1]["kind"], json!("picture"));
    assert_eq!(kept[1]["shots"], json!([made["id"]]));
    assert!(root.join(kept[1]["path"].as_str().unwrap()).exists());

    std::fs::write(&own, "tall").unwrap();
    let phone = format!("#{}", copy["number"]);
    call(
        "film_set_captions",
        json!({"film": phone, "shot": made["id"], "captions": []}),
    );
    call(
        "film_remove_sound",
        json!({"film": phone, "sound": copy["sounds"][0]["id"]}),
    );
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "wide");
    assert_eq!(call("film_read", json!({"film": named})), first);
}

#[test]
fn a_size_a_length_or_a_time_out_of_range_is_refused() {
    let scratch = crate::common::Scratch::new("film-tools-refused");
    let server = scratch.server();
    let root = scratch.path();
    let film = structured(server.call("film_add", json!({"title": "Launch"}), Some(root)));
    let named = format!("#{}", film["number"]);
    for (tool, args) in [
        ("film_set_size", json!({"film": named, "size": "phone"})),
        (
            "film_add_shot",
            json!({"film": named, "title": "Claim", "line": "Why", "seconds": 0}),
        ),
        ("film_frames", json!({"film": named})),
        ("film_frames", json!({"film": named, "time": 9})),
    ] {
        let answer = server.call(tool, args.clone(), Some(root));
        assert!(answer.is_err(), "{tool} {args}");
    }
}
