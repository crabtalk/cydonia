//! The "New …" choices a project offers: a session as each agent, a board, an
//! article, a canvas, a design, a film or a table.

use crate::{
    model::{project::Machine, workspace::Workspace},
    view::kit::{
        icon,
        menu::{self, Act},
        text::KindName as _,
    },
};
use artifact::kind::Kind;
use bezel::{
    gpui::{Context, SharedString, Window},
    ui::{
        icons::{self, Icon},
        menu::Item,
    },
};
use std::path::Path;

const VISUAL: &str = "New visual";

/// What a "New …" choice makes.
#[derive(Clone)]
pub(crate) enum New {
    /// As the agent with this id, or as the one a new session resolves to —
    /// see [`Workspace::session_identity`].
    Session(Option<SharedString>),
    Board,
    Article,
    Canvas,
    Design,
    Film,
    Table,
}

impl New {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Session(_) => "New session",
            Self::Board => "New board",
            Self::Article => "New article",
            Self::Canvas => "New canvas",
            Self::Design => "New design",
            Self::Film => "New film",
            Self::Table => "New table",
        }
    }

    pub(crate) fn icon(&self) -> Icon {
        match self {
            Self::Session(_) => icons::social::MessageCirclePlus.into(),
            Self::Board => icons::development::SquareKanban.into(),
            Self::Article => icons::files::FilePlus.into(),
            Self::Canvas => icons::layout::PanelsTopLeft.into(),
            Self::Design => icon::kind_icon(Kind::Design),
            Self::Film => icon::kind_icon(Kind::Film),
            Self::Table => icons::files::Table2.into(),
        }
    }
}

/// What `workspace` offers to make, in menu order.
pub(crate) struct Offered {
    pub(crate) sessions: bool,
    /// The agents a session can start as: id, name and mark.
    pub(crate) agents: Vec<(SharedString, String, Icon)>,
    /// The project entry types that are switched on.
    pub(crate) kinds: Vec<New>,
}

/// What `workspace` offers to make on `machine`, the agents `machine` keeps
/// whose workspace is `home` first.
pub(crate) fn offered(workspace: &Workspace, machine: Machine, home: Option<&Path>) -> Offered {
    let features = &workspace.settings.features;
    let mut agents: Vec<(SharedString, String, Icon, bool)> = workspace
        .listed_on(machine)
        .into_iter()
        .map(|identity| {
            let icon =
                workspace
                    .identity_icon(machine, identity)
                    .unwrap_or_else(|| match machine {
                        Machine::Local => icons::social::MessageCircle.into(),
                        Machine::Saved(_) => icons::development::Bot.into(),
                    });
            let here = Some(identity.workspace.as_path()) == home;
            (
                identity.id.clone().into(),
                identity.name.clone(),
                icon,
                here,
            )
        })
        .collect();
    agents.sort_by_key(|(.., here)| !here);
    let agents = agents
        .into_iter()
        .map(|(id, name, icon, _)| (id, name, icon))
        .collect();
    let kinds = [
        (features.boards, New::Board),
        (true, New::Article),
        (features.canvases, New::Canvas),
        (features.designs, New::Design),
        (features.films, New::Film),
        (features.tables, New::Table),
    ]
    .into_iter()
    .filter_map(|(on, kind)| on.then_some(kind))
    .collect();
    Offered {
        sessions: features.sessions,
        agents,
        kinds,
    }
}

/// The menu rows for `offered`, by name: a row a kind, the canvas, the design
/// and the film in a "New visual" submenu where more than one is on, and "New
/// session", a submenu of agents where there is more than one. `act` is what
/// picking one does. A lone "New session" is [`New::Session`] of `None`.
pub(crate) fn rows<V: 'static>(
    offered: Offered,
    act: impl Fn(New) -> Box<dyn Fn(&mut V, &mut Window, &mut Context<V>)>,
) -> Vec<(Item, Act<V>)> {
    let entry = |label: &'static str, kind: New| {
        menu::row(Item::action(label).with_icon(kind.icon()), act(kind))
    };
    let mut rows = Vec::new();
    if offered.sessions {
        let session = New::Session(None);
        let label = session.label();
        let row = if offered.agents.len() > 1 {
            let picks = offered
                .agents
                .into_iter()
                .map(|(id, name, icon)| {
                    menu::row(
                        Item::action(name).with_icon(icon),
                        act(New::Session(Some(id))),
                    )
                })
                .collect();
            menu::submenu(label, session.icon(), picks)
        } else {
            entry(label, session)
        };
        rows.push((label, row));
    }
    let (mut visual, mut kinds): (Vec<New>, Vec<New>) = offered
        .kinds
        .into_iter()
        .partition(|kind| matches!(kind, New::Canvas | New::Design | New::Film));
    if visual.len() > 1 {
        let picks = visual
            .into_iter()
            .map(|kind| {
                let label = match &kind {
                    New::Film => Kind::Film,
                    New::Design => Kind::Design,
                    _ => Kind::Canvas,
                }
                .label();
                entry(label, kind)
            })
            .collect();
        rows.push((VISUAL, menu::submenu(VISUAL, icons::shapes::Shapes, picks)));
    } else {
        kinds.append(&mut visual);
    }
    rows.extend(kinds.into_iter().map(|kind| {
        let label = kind.label();
        (label, entry(label, kind))
    }));
    rows.sort_by_key(|(label, _)| *label);
    rows.into_iter().map(|(_, row)| row).collect()
}
