//! The rows and triggers every view's [`ContextMenu`] is built from, and the
//! window's own menus — the band's and the launch screen's — keyed by
//! [`Menu`].

use crate::view::{component::file::external, window::root::Cydonia};
use bezel::{
    gpui::{self, AnyElement, Context, Div, SharedString, Stateful, Window, prelude::*},
    motion::{Fade, Painter},
    theme::Theme,
    ui::{
        context_menu::{ContextMenu, Place},
        icons::{self, Icon},
        menu::Item,
        widgets::{ButtonStyle, Buttons},
    },
};
use std::path::PathBuf;

/// What a row does when it is picked, handed the rest of the path — which of a
/// submenu's rows it was, and empty for a row that opens nothing.
pub(crate) type Act<V = Cydonia> = Box<dyn Fn(&mut V, &[usize], &mut Window, &mut Context<V>)>;

/// The rows a menu opens with, built when it opens.
pub(crate) type Rows<V = Cydonia> =
    Box<dyn Fn(&mut V, &mut Window, &mut Context<V>) -> Vec<(Item, Act<V>)>>;

/// How a menu's trigger is revealed.
#[derive(Clone, Copy)]
pub(crate) enum Reveal {
    /// Always on show.
    Always,
    /// While the hover group of this name is hovered.
    Group(&'static str),
    /// On show or not, as the caller decided.
    Shown(bool),
}

/// Which of the window's own menus is open.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Menu {
    /// The agents on offer under `New session`, on the screen a project with
    /// nothing open shows — see [`crate::view::window::root::Cydonia::launch`].
    Launch,
}

/// One row of a menu, and what picking it does.
pub(crate) fn row<V: 'static>(
    item: Item,
    act: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> (Item, Act<V>) {
    (
        item,
        Box::new(move |this, _, window, cx| act(this, window, cx)),
    )
}

/// Show `path` in the file manager, and put it on the clipboard.
pub(crate) fn on_disk<V: 'static>(path: PathBuf) -> [(Item, Act<V>); 2] {
    let copied = path.to_string_lossy().into_owned();
    [
        row::<V>(
            Item::action(external::REVEAL).with_icon(icons::files::FolderOpen),
            move |_, _, cx| external::reveal(path.clone(), cx),
        ),
        row::<V>(
            Item::action("Copy Path").with_icon(icons::text::Copy),
            move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone())),
        ),
    ]
}

/// A line of plain text, read and never chosen.
pub(crate) fn note<V: 'static>(text: impl Into<SharedString>) -> (Item, Act<V>) {
    (Item::Note(text.into()), Box::new(|_, _, _, _| {}))
}

/// A heading over the rows after it, read and never chosen.
pub(crate) fn heading<V: 'static>(text: impl Into<SharedString>) -> (Item, Act<V>) {
    (Item::Heading(text.into()), Box::new(|_, _, _, _| {}))
}

/// A row that drops a panel of rows of its own. Picking one of those is what
/// acts; the submenu row itself only opens.
pub(crate) fn submenu<V: 'static>(
    label: impl Into<SharedString>,
    icon: impl Into<Icon>,
    rows: Vec<(Item, Act<V>)>,
) -> (Item, Act<V>) {
    let (items, acts): (Vec<Item>, Vec<Act<V>>) = rows.into_iter().unzip();
    let item = Item::submenu(label, items).with_icon(icon);
    let act: Act<V> = Box::new(move |this, path, window, cx| {
        if let Some((&at, rest)) = path.split_first()
            && let Some(act) = acts.get(at)
        {
            act(this, rest, window, cx);
        }
    });
    (item, act)
}

/// A switchable row's name with the value it is on. A submenu row is one line
/// and has no column for a value, so what a thing is set to is written into
/// what it is called.
pub(crate) fn set_to(name: &str, value: Option<SharedString>) -> SharedString {
    match value {
        Some(value) => format!("{name}: {value}").into(),
        None => name.into(),
    }
}

/// A submenu with a checked row per option. Picking one hands its value to `pick`.
pub(crate) fn switch<V: 'static, T: Copy + PartialEq + 'static>(
    name: &str,
    icon: impl Into<Icon>,
    options: Vec<(T, Icon, &'static str)>,
    current: T,
    value_in_label: bool,
    pick: impl Fn(&mut V, T, &mut Window, &mut Context<V>) + 'static,
) -> (Item, Act<V>) {
    let pick = std::rc::Rc::new(pick);
    let on = options
        .iter()
        .find(|(value, ..)| *value == current)
        .map(|(_, _, label)| SharedString::from(*label));
    let rows = options
        .into_iter()
        .map(|(value, glyph, label)| {
            let pick = pick.clone();
            row::<V>(
                Item::action(label)
                    .with_icon(glyph)
                    .checked(value == current),
                move |this, window, cx| pick(this, value, window, cx),
            )
        })
        .collect();
    let label = if value_in_label {
        set_to(name, on)
    } else {
        name.into()
    };
    submenu(label, icon, rows)
}

/// Groups of rows, one after another with a separator between each two. Empty
/// groups are dropped, so no separator stands at an end or beside another.
pub(crate) fn sections<V: 'static>(
    groups: impl IntoIterator<Item = Vec<(Item, Act<V>)>>,
) -> Vec<(Item, Act<V>)> {
    let mut rows = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !rows.is_empty() {
            // A hit names a row by its position, so the separator holds one
            // too, with nothing behind it.
            let nothing: Act<V> = Box::new(|_, _, _, _| {});
            rows.push((Item::Separator, nothing));
        }
        rows.extend(group);
    }
    rows
}

/// A view that hangs menus of its own, from the [`ContextMenu`] it holds.
pub(crate) trait MenuHost: Sized + 'static {
    /// Which of the view's menus is up.
    type Key: PartialEq + 'static;

    fn menu(&self) -> &ContextMenu<Self, Self::Key>;

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, Self::Key>;

    /// Open `menu` at `place` with the rows `rows` builds, or shut it when it
    /// is the one up.
    fn toggle_menu(
        &mut self,
        menu: Self::Key,
        place: Place,
        rows: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> Vec<(Item, Act<Self>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        ContextMenu::toggle(
            self,
            Self::menu_mut,
            menu,
            place,
            |this, window, cx| chooser(rows(this, window, cx)),
            window,
            cx,
        );
    }

    /// `el`, noting each press for `menu` so a press on the trigger of the
    /// menu that is up shuts it rather than reopening it.
    fn menu_trigger<E: gpui::StatefulInteractiveElement>(
        &self,
        el: E,
        menu: Self::Key,
        cx: &Context<Self>,
    ) -> E {
        ContextMenu::trigger(el, Self::menu_mut, menu, cx)
    }

    /// The menu `menu`, placed, while it is on screen: what its trigger hangs
    /// beside itself.
    fn menu_here(
        &self,
        menu: &Self::Key,
        id: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.menu().render_for(menu, id, Self::menu_mut, window, cx)
    }
}

impl MenuHost for Cydonia {
    type Key = Menu;

    fn menu(&self) -> &ContextMenu<Self, Menu> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, Menu> {
        &mut self.menu
    }
}

impl Cydonia {
    /// Shut whichever menu is open, leaving the focus where it is.
    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) {
        ContextMenu::close(self, |this| &mut this.menu, cx);
    }
}

/// `rows` as a [`ContextMenu`] takes them: the items, and what choosing the
/// one at a path runs.
pub(crate) fn chooser<V: 'static>(rows: Vec<(Item, Act<V>)>) -> (Vec<Item>, Act<V>) {
    let (items, acts): (Vec<Item>, Vec<Act<V>>) = rows.into_iter().unzip();
    let choose: Act<V> = Box::new(move |this, path, window, cx| {
        if let Some((&row, rest)) = path.split_first()
            && let Some(act) = acts.get(row)
        {
            act(this, rest, window, cx);
        }
        cx.notify();
    });
    (items, choose)
}

/// A `···` or `+` that opens a menu, as `reveal` says. `open` keeps it on
/// show whatever `reveal` says: by then the pointer is over the menu, not the
/// row that opened it.
pub(crate) fn button<V: 'static>(
    id: impl Into<SharedString>,
    mark: impl Into<Icon>,
    reveal: Reveal,
    open: bool,
    cx: &Context<V>,
) -> Stateful<Div> {
    let id = id.into();
    // The glyph is built here rather than taken, the way
    // `Buttons::icon_button` builds its own: a trigger's mark is the
    // trigger's metric, not the caller's.
    let button = Theme::of(cx)
        .icon_button(
            mark,
            ButtonStyle::Ghost,
            Some(Fade::new(Painter::of(cx), id.clone())),
        )
        .id(id)
        .flex_none()
        .relative();
    match reveal {
        _ if open => button,
        Reveal::Always => button,
        Reveal::Group(group) => button.invisible().group_hover(group, |el| el.visible()),
        Reveal::Shown(shown) => button.when(!shown, |el| el.hidden()),
    }
}
