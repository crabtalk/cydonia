//! Activity and token usage across the open projects. Activity is what the
//! window holds of each project; usage is the runtime's
//! (`projects::Handler::usage`). Costs are not here: they need the price
//! list, and are worked out when drawn.

use crate::model::project::Project;
use bezel::gpui::App;
use chrono::NaiveDate;
use protocol::project::Usage;
use runtime::usage;
use std::collections::{HashMap, HashSet};

/// The ranges spend is shown over, in days.
pub const RANGES: [u32; 3] = [7, 30, 90];

/// How many days the heatmap covers: 53 weeks.
pub const HEAT_DAYS: u32 = 53 * 7;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Day {
    pub date: String,
    /// Sessions a message was sent in that day.
    pub sessions: u64,
    pub articles: u64,
    pub cards: u64,
}

impl Day {
    pub fn total(&self) -> u64 {
        self.sessions + self.articles + self.cards
    }
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    /// [`HEAT_DAYS`] of activity, oldest first, today last.
    pub heat: Vec<Day>,
    /// The range's usage, as the runtime answered it.
    pub usage: Usage,
}

/// What the open projects hold that activity is counted from.
#[derive(Clone, Debug, Default)]
pub struct Activity {
    /// Each session's send times, in Unix seconds.
    pub sessions: Vec<Vec<u64>>,
    /// Article ids.
    pub articles: Vec<String>,
    /// Card ids.
    pub cards: Vec<String>,
}

impl Activity {
    /// From the sessions, articles and boards the window holds of `projects`.
    pub fn held(projects: &[Project], cx: &App) -> Self {
        let mut activity = Self::default();
        for project in projects {
            activity.sessions.extend(
                project
                    .sessions
                    .iter()
                    .map(|held| held.chat.read(cx).sent_at.values().copied().collect()),
            );
            activity
                .articles
                .extend(project.articles.iter().map(|article| article.id.clone()));
            for held in &project.boards {
                activity.cards.extend(
                    held.board
                        .read(cx)
                        .columns
                        .iter()
                        .flat_map(|column| &column.cards)
                        .map(|card| card.id.clone()),
                );
            }
        }
        activity
    }
}

impl Activity {
    /// [`HEAT_DAYS`] of activity up to `today`, bucketed by local day.
    pub fn heat(&self, today: NaiveDate) -> Vec<Day> {
        let mut heat: Vec<Day> = usage::dates(HEAT_DAYS, today)
            .into_iter()
            .map(|date| Day {
                date,
                ..Day::default()
            })
            .collect();
        let index: HashMap<String, usize> = heat
            .iter()
            .enumerate()
            .map(|(ix, day)| (day.date.clone(), ix))
            .collect();
        let at = |ms: i64| usage::local_day(ms / 1000).and_then(|day| index.get(&day).copied());

        for sent in &self.sessions {
            let worked: HashSet<usize> = sent
                .iter()
                .filter_map(|sent| i64::try_from(*sent).ok())
                .filter_map(|secs| at(secs * 1000))
                .collect();
            for ix in worked {
                heat[ix].sessions += 1;
            }
        }
        // Article and card ids are the millisecond they were minted, `-2` and
        // on for a tie.
        for id in &self.articles {
            if let Some(ix) = minted(id).and_then(at) {
                heat[ix].articles += 1;
            }
        }
        for id in &self.cards {
            if let Some(ix) = minted(id).and_then(at) {
                heat[ix].cards += 1;
            }
        }
        heat
    }
}

/// The millisecond an id was minted at.
fn minted(id: &str) -> Option<i64> {
    id.split('-').next()?.parse().ok()
}
