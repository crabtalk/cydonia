//! The marks entries and teams wear.

use crate::model::workspace::{Member, Showing, Workspace};
use artifact::kind::Kind;
use bezel::{
    gpui::{App, Image, Img, Styled as _, img, px},
    ui::icons::{self, Icon, Icons, glyph},
};
use protocol::team::Team;
use std::sync::Arc;

/// What a team's icon is picked from, in sections: the glyphs a team is likely
/// to be named after. Only these are linked into the binary.
pub(crate) const TEAM_ICONS: &[(&str, Icons)] = &[
    (
        "People & roles",
        &[
            ("users", glyph::Users),
            ("user", glyph::User),
            ("contact", glyph::Contact),
            ("briefcase", glyph::Briefcase),
            ("graduation-cap", glyph::GraduationCap),
            ("crown", glyph::Crown),
            ("handshake", glyph::Handshake),
            ("heart-handshake", glyph::HeartHandshake),
            ("hand-helping", glyph::HandHelping),
        ],
    ),
    (
        "Build & code",
        &[
            ("code", glyph::Code),
            ("terminal", glyph::Terminal),
            ("git-branch", glyph::GitBranch),
            ("git-pull-request", glyph::GitPullRequest),
            ("bug", glyph::Bug),
            ("wrench", glyph::Wrench),
            ("hammer", glyph::Hammer),
            ("settings", glyph::Settings),
            ("cpu", glyph::Cpu),
            ("database", glyph::Database),
            ("server", glyph::Server),
            ("cloud", glyph::Cloud),
            ("package", glyph::Package),
            ("blocks", glyph::Blocks),
            ("puzzle", glyph::Puzzle),
            ("layers", glyph::Layers),
            ("workflow", glyph::Workflow),
        ],
    ),
    (
        "Ship & run",
        &[
            ("rocket", glyph::Rocket),
            ("zap", glyph::Zap),
            ("gauge", glyph::Gauge),
            ("activity", glyph::Activity),
            ("shield", glyph::Shield),
            ("shield-check", glyph::ShieldCheck),
            ("lock", glyph::Lock),
            ("key", glyph::Key),
            ("bell", glyph::Bell),
            ("flag", glyph::Flag),
            ("target", glyph::Target),
            ("radar", glyph::Radar),
        ],
    ),
    (
        "Think & research",
        &[
            ("lightbulb", glyph::Lightbulb),
            ("brain", glyph::Brain),
            ("flask-conical", glyph::FlaskConical),
            ("microscope", glyph::Microscope),
            ("telescope", glyph::Telescope),
            ("atom", glyph::Atom),
            ("calculator", glyph::Calculator),
            ("chart-line", glyph::ChartLine),
            ("chart-pie", glyph::ChartPie),
            ("search", glyph::Search),
            ("scan-eye", glyph::ScanEye),
            ("eye", glyph::Eye),
            ("compass", glyph::Compass),
            ("map", glyph::Map),
        ],
    ),
    (
        "Write & design",
        &[
            ("pen-tool", glyph::PenTool),
            ("feather", glyph::Feather),
            ("palette", glyph::Palette),
            ("brush", glyph::Brush),
            ("book-open", glyph::BookOpen),
            ("notebook-pen", glyph::NotebookPen),
            ("file-text", glyph::FileText),
            ("newspaper", glyph::Newspaper),
            ("message-square", glyph::MessageSquare),
            ("megaphone", glyph::Megaphone),
            ("mic", glyph::Mic),
            ("camera", glyph::Camera),
        ],
    ),
    (
        "Plan & organise",
        &[
            ("calendar", glyph::Calendar),
            ("clock", glyph::Clock),
            ("list-checks", glyph::ListChecks),
            ("clipboard-list", glyph::ClipboardList),
            ("kanban", glyph::Kanban),
            ("inbox", glyph::Inbox),
            ("archive", glyph::Archive),
            ("folder", glyph::Folder),
            ("tag", glyph::Tag),
            ("bookmark", glyph::Bookmark),
            ("route", glyph::Route),
        ],
    ),
    (
        "Nature & places",
        &[
            ("sun", glyph::Sun),
            ("moon", glyph::Moon),
            ("star", glyph::Star),
            ("sparkles", glyph::Sparkles),
            ("flame", glyph::Flame),
            ("leaf", glyph::Leaf),
            ("sprout", glyph::Sprout),
            ("tree-pine", glyph::TreePine),
            ("flower", glyph::Flower),
            ("mountain", glyph::Mountain),
            ("droplet", glyph::Droplet),
            ("globe", glyph::Globe),
            ("building", glyph::Building),
            ("house", glyph::House),
            ("anchor", glyph::Anchor),
        ],
    ),
    (
        "Animals",
        &[
            ("bird", glyph::Bird),
            ("cat", glyph::Cat),
            ("dog", glyph::Dog),
            ("fish", glyph::Fish),
            ("rabbit", glyph::Rabbit),
            ("squirrel", glyph::Squirrel),
            ("turtle", glyph::Turtle),
            ("panda", glyph::Panda),
        ],
    ),
    (
        "Things",
        &[
            ("coffee", glyph::Coffee),
            ("gem", glyph::Gem),
            ("trophy", glyph::Trophy),
            ("medal", glyph::Medal),
            ("gift", glyph::Gift),
            ("gamepad-2", glyph::Gamepad2),
            ("ghost", glyph::Ghost),
            ("bot", glyph::Bot),
            ("heart", glyph::Heart),
            ("hexagon", glyph::Hexagon),
            ("shapes", glyph::Shapes),
        ],
    ),
];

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
            .and_then(|name| Icon::named_in(TEAM_ICONS, name))
            .unwrap_or(icons::account::Users.into())
    }
}

/// An MCP server's own icon, where a row's mark stands.
pub(crate) fn picture(icon: Arc<Image>) -> Img {
    img(icon).size(px(14.)).flex_none().rounded(px(3.))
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
