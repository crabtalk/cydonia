use artifact::{
    board::{Board, Page, View},
    project::Project as _,
    testing::Scratch,
};
use cydonia_runtime::Runtime;
use protocol::{
    board::{Event, Held},
    boards::Handler as _,
    projects::Handler as _,
};

/// A runtime holding `scratch` open, with a board keyed `key` and one lane,
/// and the events so far taken.
fn board(runtime: &mut Runtime, scratch: &Scratch, key: &str) -> (Board, String) {
    let made: Board = runtime
        .boards()
        .create(
            scratch.path().to_path_buf(),
            key.into(),
            key.into(),
            View::Lanes,
        )
        .expect("a board")
        .into();
    let lane = runtime
        .boards()
        .add_column(
            scratch.path().to_path_buf(),
            made.id.clone(),
            "Todo".into(),
            None,
            false,
        )
        .expect("a lane");
    runtime.take();
    (made, lane)
}

fn held(runtime: &mut Runtime, scratch: &Scratch, id: &str) -> Board {
    runtime
        .boards()
        .list(scratch.path().to_path_buf())
        .unwrap()
        .into_iter()
        .map(Board::from)
        .find(|board| board.id == id)
        .expect("held")
}

fn texts(board: &Board) -> Vec<(Option<u64>, String)> {
    board.columns[0]
        .cards
        .iter()
        .map(|card| (card.handle, card.text.clone()))
        .collect()
}

#[test]
fn opening_a_project_lists_its_boards_and_a_write_is_emitted_and_saved() {
    let scratch = Scratch::new("boards");
    scratch
        .store()
        .create_board("Roadmap", "ROAD", View::Lanes)
        .unwrap();
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let listed = runtime.take().boards;
    let [Event::Listed(shelf)] = listed.as_slice() else {
        panic!("{listed:?}");
    };
    assert_eq!(shelf.boards.len(), 1);
    let id = shelf.boards[0].board.id.clone();

    let lane = runtime
        .boards()
        .add_column(
            scratch.path().to_path_buf(),
            id.clone(),
            "Todo".into(),
            None,
            false,
        )
        .unwrap();
    let card = runtime
        .boards()
        .add_card(
            scratch.path().to_path_buf(),
            id.clone(),
            lane,
            "Ship it".into(),
            false,
            Some("session".into()),
        )
        .unwrap();
    let events = runtime.take().boards;
    assert_eq!(events.len(), 2);
    let Some(Event::Changed { board, .. }) = events.last() else {
        panic!("{events:?}");
    };
    let board = Board::from(board.clone());
    assert_eq!(
        board.handle_of(board.card(&card).unwrap()).as_deref(),
        Some("ROAD-1")
    );

    runtime.settle_writes();
    let saved = scratch.store().board(&id).unwrap();
    assert_eq!(texts(&saved), [(Some(1), "Ship it".to_owned())]);
    assert_eq!(
        saved.card(&card).unwrap().session.as_deref(),
        Some("session")
    );
}

#[test]
fn a_write_over_another_writers_save_lands_on_top_of_it() {
    let scratch = Scratch::new("boards");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let (made, lane) = board(&mut runtime, &scratch, "PLAN");
    runtime.settle_writes();

    let other = scratch.store();
    let mut theirs = other.board(&made.id).unwrap();
    theirs.add_card(&lane, "theirs".into());
    other.save_board(&mut theirs).unwrap();

    runtime
        .boards()
        .add_card(
            scratch.path().to_path_buf(),
            made.id.clone(),
            lane,
            "mine".into(),
            false,
            None,
        )
        .unwrap();
    runtime.settle_writes();

    let expected = [(Some(1), "theirs".to_owned()), (Some(2), "mine".to_owned())];
    assert_eq!(texts(&other.board(&made.id).unwrap()), expected);
    let events = runtime.take().boards;
    let Some(Event::Read { board, .. }) = events.last() else {
        panic!("{events:?}");
    };
    assert_eq!(texts(&Board::from(board.clone())), expected);
    assert_eq!(texts(&held(&mut runtime, &scratch, &made.id)), expected);
}

#[test]
fn a_draft_over_a_page_that_changed_since_is_refused() {
    let scratch = Scratch::new("boards");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let (made, lane) = board(&mut runtime, &scratch, "ROAD");
    let card = runtime
        .boards()
        .add_card(
            scratch.path().to_path_buf(),
            made.id.clone(),
            lane,
            "first".into(),
            false,
            None,
        )
        .unwrap();
    let page = Page::Card(card.clone());

    let stale = runtime.boards().rewrite_page(
        scratch.path().to_path_buf(),
        made.id.clone(),
        page.clone(),
        "something else".into(),
        "mine".into(),
    );
    assert!(stale.is_err());
    let empty = runtime.boards().rewrite_page(
        scratch.path().to_path_buf(),
        made.id.clone(),
        page.clone(),
        "first".into(),
        " ".into(),
    );
    assert!(empty.is_err());
    assert_eq!(
        runtime.boards().rewrite_page(
            scratch.path().to_path_buf(),
            made.id.clone(),
            page,
            "first".into(),
            "second".into(),
        ),
        Ok(())
    );
    let board = held(&mut runtime, &scratch, &made.id);
    assert_eq!(board.card(&card).unwrap().text, "second");
}

#[test]
fn a_key_is_one_boards_and_rekeying_renames_the_cards_waiting_on_it() {
    let scratch = Scratch::new("boards");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let (road, road_lane) = board(&mut runtime, &scratch, "ROAD");
    let (dev, dev_lane) = board(&mut runtime, &scratch, "DEV");
    assert!(
        runtime
            .boards()
            .create(
                scratch.path().to_path_buf(),
                "Again".into(),
                "road".into(),
                View::Lanes
            )
            .is_err()
    );
    let blocker = runtime
        .boards()
        .add_card(
            scratch.path().to_path_buf(),
            road.id.clone(),
            road_lane,
            "blocker".into(),
            false,
            None,
        )
        .unwrap();
    let waiter = runtime
        .boards()
        .add_card(
            scratch.path().to_path_buf(),
            dev.id.clone(),
            dev_lane,
            "waiter".into(),
            false,
            None,
        )
        .unwrap();

    assert_eq!(
        runtime.boards().set_blockers(
            scratch.path().to_path_buf(),
            dev.id.clone(),
            waiter.clone(),
            vec!["ROAD-9".into()]
        ),
        Err("ROAD-9".to_owned())
    );
    assert_eq!(
        runtime.boards().set_blockers(
            scratch.path().to_path_buf(),
            dev.id.clone(),
            waiter.clone(),
            vec!["ROAD-1".into()]
        ),
        Ok(vec!["ROAD-1".to_owned()])
    );
    let road_now = held(&mut runtime, &scratch, &road.id);
    assert_eq!(road_now.card(&blocker).unwrap().blocks, ["DEV-1"]);

    runtime
        .boards()
        .rename(
            scratch.path().to_path_buf(),
            road.id.clone(),
            "Plans".into(),
            Some("PLAN".into()),
        )
        .unwrap();
    let dev_now = held(&mut runtime, &scratch, &dev.id);
    assert_eq!(dev_now.card(&waiter).unwrap().blocked_by, ["PLAN-1"]);

    assert!(
        runtime
            .boards()
            .remove_card(scratch.path().to_path_buf(), road.id.clone(), blocker)
    );
    let dev_now = held(&mut runtime, &scratch, &dev.id);
    assert!(dev_now.card(&waiter).unwrap().blocked_by.is_empty());
}

#[test]
fn a_board_another_writer_made_arrives_on_a_read() {
    let scratch = Scratch::new("boards");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    runtime.take();
    let made = scratch
        .store()
        .create_board("Elsewhere", "ELSE", View::Lanes)
        .unwrap();

    runtime.boards().reload(scratch.path().to_path_buf(), None);
    runtime.settle_writes();
    let events = runtime.take().boards;
    let [Event::Listed(shelf)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert!(
        shelf
            .boards
            .iter()
            .any(|held: &Held| held.board.id == made.id)
    );
}

#[test]
fn a_board_another_writer_saves_is_read_again_by_the_runtime_alone() {
    let scratch = Scratch::new("boards");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let (made, lane) = board(&mut runtime, &scratch, "WATCH");
    runtime.settle_writes();

    let other = scratch.store();
    let mut theirs = other.board(&made.id).unwrap();
    theirs.add_card(&lane, "theirs".into());
    other.save_board(&mut theirs).unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let read = loop {
        runtime.poll();
        runtime.settle_writes();
        let read = runtime
            .take()
            .boards
            .into_iter()
            .find_map(|event| match event {
                Event::Read { board, .. } => Some(Board::from(board)),
                _ => None,
            });
        if let Some(read) = read {
            break read;
        }
        assert!(std::time::Instant::now() < deadline, "never read again");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(texts(&read), [(Some(1), "theirs".to_owned())]);
}

#[test]
fn a_draft_over_another_writers_rewrite_is_refused_and_left_unsaved() {
    let scratch = Scratch::new("boards");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let (made, lane) = board(&mut runtime, &scratch, "DRAFT");
    let card = runtime
        .boards()
        .add_card(
            scratch.path().to_path_buf(),
            made.id.clone(),
            lane,
            "first".into(),
            false,
            None,
        )
        .unwrap();
    runtime.settle_writes();
    runtime.take();

    let other = scratch.store();
    let mut theirs = other.board(&made.id).unwrap();
    theirs.rewrite_card(&card, "theirs");
    other.save_board(&mut theirs).unwrap();

    let sent = runtime.boards().rewrite_page(
        scratch.path().to_path_buf(),
        made.id.clone(),
        Page::Card(card.clone()),
        "first".into(),
        "mine".into(),
    );
    assert_eq!(sent, Ok(()));
    runtime.settle_writes();

    let events = runtime.take().boards;
    let Some(Event::Refused { board, .. }) = events.last() else {
        panic!("{events:?}");
    };
    assert_eq!(
        Board::from(board.clone()).card(&card).unwrap().text,
        "theirs"
    );
    assert_eq!(
        other.board(&made.id).unwrap().card(&card).unwrap().text,
        "theirs"
    );
    assert_eq!(
        held(&mut runtime, &scratch, &made.id)
            .card(&card)
            .unwrap()
            .text,
        "theirs"
    );
}

#[test]
fn an_archived_board_is_listed_with_its_cards() {
    let scratch = Scratch::new("boards");
    let store = scratch.store();
    let mut board = store.create_board("Archive", "ARC", View::Lanes).unwrap();
    let column = board.add_column("Todo").id.clone();
    board.add_card(&column, "Preserve this card".into());
    board.archived = true;
    store.save_board(&mut board).unwrap();

    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let listed = runtime.take().boards;
    let [Event::Listed(shelf)] = listed.as_slice() else {
        panic!("{listed:?}");
    };
    let held = &shelf.boards[0].board;
    assert!(held.archived);
    assert_eq!(held.columns[0].cards.len(), 1);
}

#[test]
fn a_draft_over_another_writers_busy_tag_keeps_the_tag_and_its_session() {
    let scratch = Scratch::new("boards");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let (made, lane) = board(&mut runtime, &scratch, "BUSY");
    let card = runtime
        .boards()
        .add_card(
            scratch.path().to_path_buf(),
            made.id.clone(),
            lane,
            "first".into(),
            false,
            None,
        )
        .unwrap();
    runtime.settle_writes();

    let other = scratch.store();
    let mut theirs = other.board(&made.id).unwrap();
    theirs.set_card_busy(&card, true);
    theirs.card_mut(&card).unwrap().session = Some("agent-session".into());
    other.save_board(&mut theirs).unwrap();

    let sent = runtime.boards().rewrite_page(
        scratch.path().to_path_buf(),
        made.id.clone(),
        Page::Card(card.clone()),
        "first".into(),
        "mine".into(),
    );
    assert_eq!(sent, Ok(()));
    runtime.settle_writes();

    let saved = other.board(&made.id).unwrap();
    let saved = saved.card(&card).unwrap();
    assert_eq!(saved.text.trim_end(), "mine");
    assert!(saved.busy);
    assert_eq!(saved.session.as_deref(), Some("agent-session"));
}
