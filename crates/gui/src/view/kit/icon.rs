//! The marks entries wear.

use crate::model::workspace::{Member, Showing, Workspace};
use artifact::kind::Kind;
use bezel::{
    gpui::App,
    ui::icons::{self, Icon},
};
use runtime::team::Team;

/// The mark an entry of `kind` wears wherever it is listed or linked.
pub(crate) fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Session => icons::social::MessageCircle.into(),
        Kind::Board => icons::development::SquareKanban.into(),
        Kind::Article => icons::files::FileText.into(),
        Kind::Design => icons::layout::LayoutGrid.into(),
        Kind::Canvas => icons::layout::PanelsTopLeft.into(),
        Kind::Table => icons::files::Table2.into(),
        Kind::App => icons::development::AppWindow.into(),
    }
}

/// The mark a team of agents wears.
pub(crate) trait TeamMark {
    /// The glyph its icon names, or `users` where it names none the icon set
    /// has.
    fn mark(&self) -> Icon;
}

impl TeamMark for Team {
    fn mark(&self) -> Icon {
        self.icon
            .as_deref()
            .and_then(Icon::named)
            .unwrap_or(icons::account::Users.into())
    }
}

/// The mark a session wears: its agent's, or a session's where the agent has
/// none.
pub(crate) fn session_icon(agent: &str, workspace: &Workspace) -> Icon {
    workspace
        .agent_icon(agent)
        .unwrap_or_else(|| kind_icon(Kind::Session))
}

/// The mark the entry `member` names wears: a session's agent, else its kind's.
pub(crate) fn entry_icon(member: &Member, workspace: &Workspace, cx: &App) -> Icon {
    match workspace.showing_of(member, cx) {
        Some((_, Showing::Session(id))) => match workspace.session(id, cx) {
            Some(chat) => session_icon(&chat.entry.name, workspace),
            None => kind_icon(Kind::Session),
        },
        _ => kind_icon(member.kind()),
    }
}

/// The mark the entry `member` names wears on a card of its own, the deck's:
/// one without a frame where its kind's mark is drawn in one, since the card
/// is the frame.
pub(crate) fn card_icon(member: &Member, workspace: &Workspace, cx: &App) -> Icon {
    match member.kind() {
        Kind::Board => icons::glyph::Kanban.into(),
        Kind::Article => icons::glyph::TextAlignStart.into(),
        Kind::Session | Kind::Table | Kind::App | Kind::Canvas | Kind::Design => {
            entry_icon(member, workspace, cx)
        }
    }
}
