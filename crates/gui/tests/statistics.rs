use chrono::TimeZone as _;
use cydonia_gui::model::statistics::Activity;

#[test]
fn activity_is_bucketed_by_local_day() {
    let noon = chrono::Local
        .with_ymd_and_hms(2026, 10, 5, 12, 0, 0)
        .unwrap();
    let activity = Activity {
        // Two messages in one session that day count it once.
        sessions: vec![vec![noon.timestamp() as u64, noon.timestamp() as u64 + 60]],
        articles: Vec::new(),
        cards: vec![noon.timestamp_millis().to_string()],
    };
    let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
    let heat = activity.heat(today);
    let day = heat.iter().find(|day| day.date == "2026-10-05").unwrap();
    assert_eq!((day.sessions, day.cards), (1, 1));
}
