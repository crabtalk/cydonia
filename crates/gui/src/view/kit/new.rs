//! The "New …" choices a project offers: a session as each agent, a board, an
//! article, a canvas, a design or a table.

use crate::{
    model::{host::Host, project::Machine, workspace::Workspace},
    view::kit::{
        icon,
        menu::{self, Act},
    },
};
use artifact::kind::Kind;
use bezel::{
    gpui::{App, Context, SharedString, Window},
    ui::{
        icons::{self, Icon},
        menu::Item,
    },
};
use std::path::Path;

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
pub(crate) fn offered(
    workspace: &Workspace,
    machine: Machine,
    home: Option<&Path>,
    cx: &App,
) -> Offered {
    let features = &workspace.settings.features;
    let mut agents: Vec<(SharedString, String, Icon, bool)> = match machine {
        Machine::Local => workspace
            .listed_identities()
            .into_iter()
            .map(|identity| {
                let icon = workspace
                    .identity_icon(identity)
                    .unwrap_or_else(|| icons::social::MessageCircle.into());
                let here = Some(identity.workspace.as_path()) == home;
                (
                    identity.id.clone().into(),
                    identity.name.clone(),
                    icon,
                    here,
                )
            })
            .collect(),
        Machine::Saved(id) => Host::identities(cx, id)
            .iter()
            .map(|identity| {
                let here = Some(identity.workspace.as_path()) == home;
                let icon = workspace
                    .registry_icon(&identity.acp)
                    .unwrap_or_else(|| icons::development::Bot.into());
                (
                    identity.id.clone().into(),
                    identity.name.clone(),
                    icon,
                    here,
                )
            })
            .collect(),
    };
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

/// The menu rows for `offered`: "New session", or a submenu of agents where
/// there is more than one, then a row a kind. `act` is what picking one does.
/// A lone "New session" is [`New::Session`] of `None`.
pub(crate) fn rows<V: 'static>(
    offered: Offered,
    act: impl Fn(New) -> Box<dyn Fn(&mut V, &mut Window, &mut Context<V>)>,
) -> Vec<(Item, Act<V>)> {
    let mut rows = Vec::new();
    if offered.sessions && offered.agents.len() > 1 {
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
        let session = New::Session(None);
        rows.push(menu::submenu(session.label(), session.icon(), picks));
    } else if offered.sessions {
        rows.push(entry(New::Session(None), &act));
    }
    rows.extend(offered.kinds.into_iter().map(|kind| entry(kind, &act)));
    rows
}

fn entry<V: 'static>(
    kind: New,
    act: &impl Fn(New) -> Box<dyn Fn(&mut V, &mut Window, &mut Context<V>)>,
) -> (Item, Act<V>) {
    let item = Item::action(kind.label()).with_icon(kind.icon());
    menu::row(item, act(kind))
}
