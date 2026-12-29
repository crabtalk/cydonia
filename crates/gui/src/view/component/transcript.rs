//! The transcript — one zone per turn: the question, the work it took, the
//! answer.
//!
//! A zone is a run split: **prose the agent addressed to you is the answer
//! wherever it falls, and tool calls and thoughts are the work.** Each run of
//! work collapses under its own header, in the place it happened, so a turn
//! that ends on a tool call still shows the prose before it as prose.
//!
//! The list draws a turn as rows — see [`rows::Row`] — so a frame builds the
//! rows on screen, not every item of the turns they belong to.

use crate::{
    model::{
        served,
        session::{ChatSession, SessionId},
        terminal,
        workspace::{Member, Workspace},
    },
    view::{
        component::{
            terminal::Terminal,
            transcript::rows::{Row, Rows},
        },
        kit::{
            bubble, orb,
            selection::Selections,
            stamp,
            text::{self, elapsed, tokens},
            watch::Watch,
            web::app::{AppFrame, Fit, FrameEvent, Source},
        },
        pane::find::{self, Find, Searchable},
        window::root::{self, Cydonia},
    },
};
use artifact::{
    search::Query,
    session::{
        chat::{AppCall, ChatItem, ToolStatus},
        mode::Mode,
    },
    text::{clip, one_line},
};
use bezel::ui::tooltip::TooltipExt as _;

use bezel::{
    agent::orbs::engine::Frame,
    gpui::{
        AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, Div, ElementId, Empty,
        Entity, Focusable as _, HitboxBehavior, Pixels, SharedString, Stateful, Subscription, Task,
        WeakEntity, Window, canvas, div, prelude::*, px,
    },
    motion::Painter,
    theme::{ControlSize, Sizing as _, TextStyle, Theme, Typeset, ink},
    ui::{
        icons, scroll,
        tooltip::Tooltip,
        widgets::{ButtonStyle, Buttons as _, Icons, Layout, Status, Takeover},
    },
};
use cydonia_acp::proto::ToolKind;
use markdown::{
    Doc, Selection,
    render::selectable::{self, Pointer},
};
use protocol::{session::Connection, window::Viewed};
mod follow;
pub(crate) mod gallery;
mod rows;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::Duration,
};

const CONTENT_MAX_WIDTH: f32 = 720.;

/// The transcript's breathing room at either end. The bottom carries the
/// floating composer on top of it, so the last message scrolls clear of it.
const PAD: f32 = 28.;

/// How often a selection drag held past the stream's top or bottom edge
/// scrolls it, and the most one tick moves however far past the pointer is.
const EDGE_SCROLL_TICK: Duration = Duration::from_millis(16);
const EDGE_SCROLL_MAX: f32 = 48.;

/// The rail's marks, down the left of the pane: one dash per turn, how far it
/// stands off the edge, and the padding that carries both the gap between two
/// marks and the hitbox — a two-pixel line is not something a pointer catches.
const MARK: f32 = 16.;
const MARK_THICK: f32 = 2.;
const MARK_PAD: f32 = 5.;
const RAIL_INSET: f32 = 12.;

/// What the rail keeps clear of the pane's top and bottom edges. A session
/// with more marks than fit in what is left is slid under the opening by
/// [`rail_shift`] rather than squeezed into it.
const RAIL_PAD: f32 = 64.;

/// What a mark is painted at: the turn being read, one that is on screen with
/// it, and one that is neither.
///
/// Three rather than two, because the rail answers two questions at once — how
/// much of the session the pane is showing, and which turn of it you are on.
/// Off one value the second question has no answer; off two the first one is a
/// single dash whatever is on screen.
pub(crate) const MARK_READING: f32 = 0.6;
pub(crate) const MARK_VISIBLE: f32 = 0.38;
pub(crate) const MARK_AWAY: f32 = 0.16;

/// How long a turn's age claims its frame a second for, renewed by each one.
const CLOCK_LEASE: Duration = Duration::from_millis(1500);

/// How many of a session's app pages its agent is told of.
const TOLD_PAGES: usize = 4;

/// How much of a question its mark's tooltip carries.
const ASKED_MAX: usize = 80;

/// How far a title's head — the word that names the call — may run before the
/// rest of the line has to start truncating.
pub const HEAD_MAX: usize = 24;

/// How long a one-lined title may run before the row's ellipsis is the only
/// way to read it, and the full text is worth opening for.
const TITLE_MAX: usize = 72;

/// What a turn in flight is called while it has nothing to show yet; [`verb`]
/// picks one per turn.
const WORKING: [&str; 40] = [
    "Thinking",
    "Brewing",
    "Cultivating",
    "Simmering",
    "Percolating",
    "Distilling",
    "Weaving",
    "Conjuring",
    "Steeping",
    "Fermenting",
    "Crystallizing",
    "Synthesizing",
    "Composing",
    "Pondering",
    "Unraveling",
    "Forging",
    "Kindling",
    "Gathering",
    "Polishing",
    "Assembling",
    "Decoding",
    "Untangling",
    "Refining",
    "Shaping",
    "Hatching",
    "Coalescing",
    "Contemplating",
    "Illuminating",
    "Molding",
    "Calibrating",
    "Churning",
    "Marinating",
    "Incubating",
    "Digesting",
    "Sprouting",
    "Condensing",
    "Mulling",
    "Concocting",
    "Ruminating",
    "Orchestrating",
];

/// A message as it is drawn, and the text it was parsed from.
#[derive(Clone)]
struct Parsed {
    text: Rc<str>,
    doc: Rc<Doc>,
    /// The pictures lifted out of a question, for its gallery.
    images: Rc<[String]>,
}

/// Where a session view's scrollback sits, which of its zones are open and
/// what is selected in it.
#[derive(Default)]
pub struct State {
    galleries: RefCell<HashMap<usize, bezel::gpui::Entity<gallery::Gallery>>>,
    /// The pages of the calls that have one, by item index.
    pages: RefCell<HashMap<usize, (Entity<AppFrame>, Subscription)>>,
    /// The preview agent messages open their images in, made on first use.
    preview: RefCell<Option<bezel::gpui::Entity<super::image_preview::Preview>>>,
    list: bezel::ui::list::VariableList<Row>,
    /// What the messages near the ones on screen parse to, by item index.
    parsed: RefCell<HashMap<usize, Parsed>>,
    /// The rows [`render`] last listed.
    rows: RefCell<Rc<Rows>>,
    /// The row holding the selection, and the selected item.
    focused_row: Cell<Option<(usize, usize)>>,
    rail_selection: Rc<Cell<Option<RailSelection>>>,
    /// The turns shift-clicked on the rail, from 0 and in order, and the menu
    /// over them.
    rail_range: Rc<Cell<Option<(usize, usize)>>>,
    range_cursor: Rc<RefCell<bezel::ui::menu::Cursor>>,
    /// The run of turns the rail lights, read a frame behind.
    ///
    /// [`render`] puts every row on screen back to unmeasured before it builds
    /// the rail, so the list answers no bounds for them until it has laid out
    /// again. The rail's canvas is where it has: that is the one place in the
    /// frame the run can be taken, and the marks are coloured from it on the
    /// frame after.
    showing: Rc<RefCell<Range<usize>>>,
    pub(crate) footer_height: Rc<Cell<Pixels>>,
    /// Which runs of work are open, keyed by the run's first item index.
    work: HashMap<usize, Takeover>,
    /// Which apps' pages are open, by item index. The last of a turn is until
    /// the user says otherwise, and those before it are not.
    apps: HashMap<usize, Takeover>,
    /// Tool items whose output is showing, and thoughts that are open, by item
    /// index.
    output: HashSet<usize>,
    /// Pending copy feedback resets, one per message.
    copy_feedback: HashMap<usize, Task<()>>,
    /// Which item's text is selected, by item index.
    selection: Selections<usize>,
    /// Where the pointer is while the button is down, in window coordinates.
    drag: Option<bezel::gpui::Point<Pixels>>,
    /// Scrolls the stream while the drag is held past its top or bottom edge.
    edge_scroll: Option<Task<()>>,
    /// The working orb's geometry, reused tick to tick. The engine overwrites
    /// it every frame, so one buffer per session is what keeps a turn in
    /// flight from growing a fresh pair of vectors thirty times a second.
    orb: Rc<RefCell<Frame>>,
    /// What the pane's find bar looks for, handed over by each [`render`].
    find: RefCell<Option<Query>>,
    /// The find hit the reader is on: its item, and where in it.
    find_current: Option<(usize, Selection)>,
}

impl State {
    /// Put the stream back on its newest line, and keep it there as the answer
    /// arrives.
    ///
    /// Sending is the one gesture that says where you want to be looking: a
    /// wheel upward releases the tail ([`super::transcript::follow`]) and
    /// nothing puts it back, so a message sent after reading further up lands
    /// below the fold along with the reply to it.
    pub fn follow_tail(&self) {
        self.list
            .state
            .set_follow_mode(bezel::gpui::FollowMode::Tail);
    }

    /// Whether the page of the app at item `ix` is open: `auto` until the user
    /// opens or closes it.
    fn app_open(&self, ix: usize, auto: bool) -> bool {
        self.apps.get(&ix).copied().unwrap_or_default().get(auto)
    }

    /// Open the page of the app at item `ix`, or close it.
    fn set_app_open(&mut self, ix: usize, open: bool) {
        let mut set = Takeover::default();
        set.toggle(!open);
        self.apps.insert(ix, set);
    }

    /// Scroll the stream by `delta`, down where it is positive, as a wheel
    /// over it does.
    fn scroll_by(&self, delta: Pixels) {
        follow::wheel(&self.list.state, -delta);
        self.list.state.scroll_by(delta);
    }

    /// What the latest pages that said what they show say, in the order they
    /// are drawn.
    pub(crate) fn viewed(&self, cx: &App) -> Vec<Viewed> {
        let pages = self.pages.borrow();
        let mut said: Vec<_> = pages
            .iter()
            .filter_map(|(ix, (page, _))| Some((*ix, page.read(cx).viewed()?)))
            .collect();
        said.sort_by_key(|(ix, _)| *ix);
        let past = said.len().saturating_sub(TOLD_PAGES);
        said.drain(..past);
        said.into_iter().map(|(_, viewed)| viewed).collect()
    }

    /// The pages running, in the order of the calls they are of.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn live_pages(&self, cx: &App) -> Vec<Entity<AppFrame>> {
        let pages = self.pages.borrow();
        let mut live: Vec<_> = pages
            .iter()
            .filter(|(_, (page, _))| page.read(cx).is_live())
            .collect();
        live.sort_by_key(|(ix, _)| **ix);
        live.into_iter()
            .map(|(_, (page, _))| page.clone())
            .collect()
    }

    /// Item `ix`, whose text is `text`, as it is drawn. Parsing a long message
    /// costs milliseconds, and every frame draws the ones on screen.
    fn parsed(&self, item: Option<&ChatItem>, ix: usize, text: &str) -> Parsed {
        if let Some(held) = self.parsed.borrow().get(&ix)
            && *held.text == *text
        {
            return held.clone();
        }
        let (doc, images) = match item {
            Some(ChatItem::User(_)) => gallery::document(text),
            _ => (markdown::parse(text), Vec::new()),
        };
        let parsed = Parsed {
            text: text.into(),
            doc: Rc::new(doc),
            images: images.into(),
        };
        self.parsed.borrow_mut().insert(ix, parsed.clone());
        parsed
    }

    /// Mark `hit` as the one the reader is on, and scroll its item into view.
    fn show_find(&mut self, rows: Rows, hit: Option<(usize, Selection)>) {
        self.find_current = hit;
        let Some((item, _)) = hit else { return };
        // A pane opened this frame has no rows yet, and the first paint's sync
        // would drop a scroll aimed past them.
        self.list.sync(rows.rows.clone());
        if let Some(row) = rows.row_of(item) {
            self.list.scroll_to(row);
        }
        *self.rows.borrow_mut() = Rc::new(rows);
    }

    /// Whether the pointer is dragging the head of item `ix`'s selection.
    fn dragging_in(&self, ix: usize) -> bool {
        self.selection.dragging_in(ix)
    }

    /// Show `images` in the session's preview, opened on the one at `selected`.
    pub fn open_preview(
        &self,
        images: Vec<bezel::gpui::ImageSource>,
        selected: usize,
        cwd: &std::path::Path,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut bezel::gpui::App,
    ) {
        let preview = self
            .preview
            .borrow_mut()
            .get_or_insert_with(|| {
                cx.new(|cx| super::image_preview::Preview::new(Vec::new(), cwd, workspace, cx))
            })
            .clone();
        preview.update(cx, |preview, cx| {
            preview.images = images;
            preview.show(selected, window, cx);
        });
    }

    /// Answer the pointer over item `ix`, whose text is `doc`. A press selects
    /// the unit under it there and drops whatever another item held; a move
    /// extends by that unit.
    pub fn point(&mut self, ix: usize, pointer: Pointer, doc: &Rc<Doc>) {
        match pointer {
            Pointer::Up => self.release(),
            pointer => self.selection.point(ix, pointer, doc),
        }
    }

    /// The button came up: whatever the selection had become is what it is.
    pub fn release(&mut self) {
        self.selection.release();
        self.drag = None;
        self.edge_scroll = None;
    }

    /// How far one edge-scroll tick moves the stream: negative up, positive
    /// down, zero while the drag is over it or no press is held.
    fn edge_step(&self) -> f32 {
        let Some(drag) = self.drag.filter(|_| self.selection.pressing()) else {
            return 0.;
        };
        let viewport = self.list.state.viewport_bounds();
        // The composer floats over the bottom of the stream.
        let bottom = viewport.bottom() - self.footer_height.get();
        let past = if drag.y < viewport.top() {
            f32::from(drag.y - viewport.top())
        } else if drag.y > bottom {
            f32::from(drag.y - bottom)
        } else {
            return 0.;
        };
        (past / 2.).clamp(-EDGE_SCROLL_MAX, EDGE_SCROLL_MAX)
    }

    /// Scroll by one edge-scroll step and extend the selection to the pointer.
    /// Answers whether the drag is still past an edge.
    fn edge_scroll_tick(&mut self) -> bool {
        let step = self.edge_step();
        if step == 0. {
            self.edge_scroll = None;
            return false;
        }
        if step < 0. {
            self.list
                .state
                .set_follow_mode(bezel::gpui::FollowMode::Normal);
        }
        self.list.state.scroll_by(px(step));
        if let (Some((ix, _)), Some(doc), Some(drag)) = (
            self.selection.held(),
            self.selection.pressed_doc(),
            self.drag,
        ) && let Some((cursor, _)) = self.selection.layouts(ix).hit(drag)
        {
            self.point(ix, Pointer::Move(cursor), &doc);
        }
        true
    }

    /// Where the bar over a selection stands: the last row the run painted, in
    /// window coordinates, and the box the stream is read through.
    ///
    /// `None` while the pointer is still choosing the run, and for a press that
    /// collapsed without a drag — a caret in read-only prose is not a selection
    /// and has nothing for a bar to be about.
    pub fn selection_perch(&self) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
        if self.selection.pressing() {
            return None;
        }
        let (ix, selection) = self.selection.held()?;
        if selection.is_collapsed() {
            return None;
        }
        let head = *self.selection.layouts(ix).rects(selection).last()?;
        Some((self.list.state.viewport_bounds(), head))
    }

    /// Drop the run, and the bar over it with it.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.release();
    }

    /// What is selected, as it would be pasted, or nothing when a press
    /// collapsed without a drag behind it.
    pub fn copied(&self, chat: &ChatSession) -> Option<String> {
        let (ix, selection) = self.selection.held()?;
        let item = chat.items.get(ix)?;
        let doc = self.parsed(Some(item), ix, item.text()?).doc;
        let text = selectable::copied(&doc, selection);
        (!text.is_empty()).then_some(text)
    }
}

impl State {
    /// The turn the selection is in, from 0.
    pub(crate) fn selected_turn(&self, chat: &ChatSession) -> Option<usize> {
        let (item, _) = self.selection.held()?;
        turns(&chat.items)
            .iter()
            .position(|turn| turn.range.contains(&item))
    }

    /// Where the transcript is scrolled to, for coming back to it.
    pub(crate) fn top(&self) -> bezel::gpui::ListOffset {
        self.list.state.logical_scroll_top()
    }

    /// Back to where [`Self::top`] read, no longer following the agent.
    pub(crate) fn scroll_to_top(&self, at: bezel::gpui::ListOffset) {
        self.list
            .state
            .set_follow_mode(bezel::gpui::FollowMode::Normal);
        self.list.state.scroll_to(at);
    }

    /// Scroll to turn `ix`, from 0, the way pressing its rail mark does.
    pub(crate) fn reveal_turn(&self, ix: usize) {
        self.rail_selection.set(Some(RailSelection {
            turn: ix,
            offset: None,
        }));
        if let Some(&row) = self.rows.borrow().first.get(ix) {
            self.list.scroll_to(row);
        }
    }
}

/// A question and the answer it drew.
#[derive(Clone)]
struct Turn {
    range: Range<usize>,
}

fn turns(items: &[ChatItem]) -> Vec<Turn> {
    artifact::session::chat::turns(items)
        .into_iter()
        .map(|range| Turn { range })
        .collect()
}

/// The document an item is drawn as, for the items drawn as prose.
fn document(item: &ChatItem) -> Option<Doc> {
    match item {
        ChatItem::User(text) => Some(gallery::document(text).0),
        ChatItem::Agent(text) | ChatItem::Notice { text, .. } => Some(markdown::parse(text)),
        _ => None,
    }
}

/// Where a find's hits are: each one's item, and where in it.
type Hits = Rc<Vec<(usize, Selection)>>;

/// Every hit of `query` in the transcript's prose, by item, in order. An
/// item's source is checked before it is parsed.
pub(crate) fn hits(items: &[ChatItem], query: &Query) -> Vec<(usize, Selection)> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            artifact::search::searchable(item).is_some_and(|text| query.is_match(text.as_bytes()))
        })
        .filter_map(|(ix, item)| Some((ix, document(item)?)))
        .flat_map(|(ix, doc)| {
            find::hits(&doc, query)
                .into_iter()
                .map(move |hit| (ix, hit))
        })
        .collect()
}

/// User messages, agent responses, and session notices share selectable prose.
///
/// The session id rides in the closure rather than the item: a pointer event
/// arrives at the workspace, which holds every session, and the transcript on
/// screen is only one of them.
fn prose(
    chat: &ChatSession,
    hold: &Hold,
    ix: usize,
    text: &str,
    window: &mut Window,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let doc = hold.state.parsed(chat.items.get(ix), ix, text).doc;
    let layouts = hold.state.selection.layouts(ix);
    let washes = match hold.state.find.borrow().as_ref() {
        Some(query) => {
            let current = hold
                .state
                .find_current
                .filter(|(item, _)| *item == ix)
                .map(|(_, hit)| hit);
            find::annotations(&find::hits(&doc, query), current)
        }
        None => Vec::new(),
    };
    let body = selectable::render_with(
        ("transcript-prose", ix),
        &doc,
        &layouts,
        hold.state.selection.of(ix),
        hold.state.dragging_in(ix),
        markdown::Editing {
            annotations: &washes,
            base: Some(&chat.cwd),
            ..Default::default()
        },
        window,
        cx,
        {
            let (doc, view) = (doc.clone(), hold.view.clone());
            move |_, pointer, cx| {
                view.update(cx, |view, cx| {
                    view.state.point(ix, pointer, &doc);
                    cx.notify();
                })
                .ok();
            }
        },
    );
    let cwd = chat.cwd.clone();
    // Agent images, as (block, url) in the order they appear.
    let pictures: Rc<Vec<(usize, String)>> =
        Rc::new(if matches!(chat.items.get(ix), Some(ChatItem::User(_))) {
            Vec::new()
        } else {
            doc.blocks
                .iter()
                .enumerate()
                .filter_map(|(block, it)| match &it.kind {
                    markdown::BlockKind::Image { url, .. } if !url.is_empty() => {
                        Some((block, url.clone()))
                    }
                    _ => None,
                })
                .collect()
        });
    let hover = (!pictures.is_empty()).then(|| {
        let (pictures, layouts) = (pictures.clone(), layouts.clone());
        canvas(
            move |_, window, _| {
                pictures
                    .iter()
                    .filter_map(|(block, _)| layouts.picture_bounds(*block))
                    .map(|bounds| window.insert_hitbox(bounds, HitboxBehavior::Normal))
                    .collect::<Vec<_>>()
            },
            |_, hitboxes, window, _| {
                for hitbox in &hitboxes {
                    window.set_cursor_style(CursorStyle::PointingHand, hitbox);
                }
            },
        )
        .absolute()
        .size_0()
    });
    let focus = hold.state.selection.focus(ix, cx);
    let view = hold.view.clone();
    selectable::surface(&focus, &doc, hold.state.selection.of(ix), cx)
        .capture_any_mouse_up(move |event: &bezel::gpui::MouseUpEvent, window, cx| {
            if event.button != bezel::gpui::MouseButton::Left {
                return;
            }
            if let Some(at) = pictures.iter().position(|(block, _)| {
                layouts
                    .picture_bounds(*block)
                    .is_some_and(|bounds| bounds.contains(&event.position))
            }) {
                let clicked = view
                    .upgrade()
                    .and_then(|view| view.read(cx).state.selection.of(ix))
                    .is_none_or(|selection| selection.is_collapsed());
                if clicked {
                    let images = pictures
                        .iter()
                        .map(|(_, url)| gallery::source(url, &cwd))
                        .collect();
                    view.update(cx, |view, cx| {
                        view.state.release();
                        let workspace = view.workspace.downgrade();
                        view.state
                            .open_preview(images, at, &cwd, workspace, window, cx);
                        cx.notify();
                    })
                    .ok();
                    cx.stop_propagation();
                }
            }
        })
        .child(body)
        .children(hover)
        .into_any_element()
}

/// The glyph for a tool's category — what the ACP `kind` is for.
fn tool_icon(kind: ToolKind) -> &'static [u8] {
    match kind {
        ToolKind::Read => icons::text::Book,
        ToolKind::Edit => icons::text::Pen,
        ToolKind::Delete => icons::files::Trash,
        ToolKind::Move => icons::arrows::ArrowRight,
        ToolKind::Search => icons::text::Search,
        ToolKind::Execute => icons::development::Terminal,
        ToolKind::Think => icons::devices::Cpu,
        ToolKind::Fetch => icons::navigation::Globe,
        ToolKind::SwitchMode => icons::account::SlidersHorizontal,
        _ => icons::layout::LayoutGrid,
    }
}

/// Where a session view draws its transcript.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawn {
    /// The session's own pane: the rail beside it, the composer floating over
    /// its foot.
    Pane,
    /// Inside another entry or a drawer, where cydonia's links in it are drawn
    /// as rows, without the rail.
    Nested,
    /// [`Self::Nested`] inside a composer, with nothing floating over its
    /// foot.
    Attached,
    /// Turns `from..to` (0-based, clipped to what the session holds) in a
    /// column, without the list, the rail or a composer under them.
    Excerpt { from: usize, to: usize },
}

/// What a transcript is drawn against besides its session: the state a
/// [`SessionView`] holds, and the view to write it back through.
struct Hold<'a> {
    state: &'a State,
    view: WeakEntity<SessionView>,
    workspace: WeakEntity<Workspace>,
}

/// One view of one session's transcript: a pane's, a drawer's, or one an
/// entry embeds. Where it is scrolled, what is open in it and what is selected
/// are its own.
pub(crate) struct SessionView {
    pub(crate) session: SessionId,
    pub(crate) terminal: Option<Entity<Terminal>>,
    /// Whether the run's next terminal takes the focus: it was asked to start
    /// again from here.
    restarting: bool,
    /// The pane drawing it, as [`crate::view::pane::leaf::Leaf::entry`] names
    /// it. Only a pane's queue and find answer to it.
    pane: Option<Member>,
    workspace: Entity<Workspace>,
    root: WeakEntity<Cydonia>,
    drawn: Drawn,
    /// How wide the transcript is set: measured for a pane, given for the
    /// rest.
    width: Rc<Cell<f32>>,
    pub(crate) state: State,
    /// What the pane's find looks for.
    find: Find,
    /// The find's hits, and the [`ChatSession::revision`] they were read at.
    found: RefCell<Option<(u64, Hits)>>,
    /// The session's [`ChatSession::epoch`] the state was built against.
    epoch: u64,
    watch: Watch,
}

impl SessionView {
    pub(crate) fn new(
        session: SessionId,
        pane: Option<Member>,
        drawn: Drawn,
        width: f32,
        workspace: Entity<Workspace>,
        root: WeakEntity<Cydonia>,
        cx: &mut Context<Self>,
    ) -> Self {
        let epoch = workspace
            .read(cx)
            .session(session, cx)
            .map_or(0, |chat| chat.epoch);
        let terminal = workspace
            .read(cx)
            .session(session, cx)
            .and_then(|chat| chat.terminal.clone())
            .map(|buffer| cx.new(|cx| Terminal::for_buffer(buffer, cx)));
        let state = State::default();
        if drawn != Drawn::Pane {
            state.follow_tail();
        }
        workspace
            .update(cx, |workspace, cx| workspace.load_history(session, cx))
            .detach();
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self {
            session,
            terminal,
            restarting: false,
            pane,
            workspace,
            root,
            drawn,
            width: Rc::new(Cell::new(width)),
            state,
            find: Find::default(),
            found: RefCell::default(),
            epoch,
            watch: Watch::default(),
        }
    }

    /// Show the terminal `chat` runs in now, taking the focus where it was
    /// asked to start again from here.
    fn follow_terminal(
        &mut self,
        chat: &Entity<ChatSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let running = chat.read(cx).terminal.clone();
        let shown = self.terminal.as_ref().map(|view| &view.read(cx).buffer);
        if shown == running.as_ref() {
            return;
        }
        self.terminal = running.map(|buffer| cx.new(|cx| Terminal::for_buffer(buffer, cx)));
        if let Some(terminal) = &self.terminal
            && std::mem::take(&mut self.restarting)
        {
            window.focus(&terminal.focus_handle(cx), cx);
        }
    }

    /// The terminal of a terminal run; under one whose process ended, or in
    /// place of one, how the run stands and the way to start it again.
    fn terminal_body(&self, chat: &ChatSession, cx: &Context<Self>) -> AnyElement {
        let ended = chat
            .terminal
            .as_ref()
            .map(|buffer| buffer.read(cx).state.clone());
        let (said, start) = match &ended {
            Some(terminal::State::Running) => (None, None),
            Some(terminal::State::Exited { code, .. }) => (
                Some(format!("The agent exited with code {code}.")),
                Some("Start again"),
            ),
            Some(terminal::State::Failed(error)) => (Some(error.clone()), Some("Start again")),
            Some(terminal::State::Lost) => (
                Some("The connection was lost.".to_owned()),
                Some("Start again"),
            ),
            Some(terminal::State::Stopped) => (
                Some("The agent is not running.".to_owned()),
                Some("Start again"),
            ),
            None if chat.closed => (Some("This session is archived.".to_owned()), Some("Resume")),
            None => match chat.connection {
                Connection::Live => (
                    Some("This session is running in another window.".to_owned()),
                    None,
                ),
                Connection::Connecting => (Some("Starting the agent…".to_owned()), None),
                Connection::Idle | Connection::Lost => {
                    let refused = chat.items.iter().rev().find_map(|item| match item {
                        ChatItem::Notice { failed: true, text } => Some(text.clone()),
                        _ => None,
                    });
                    (
                        Some(refused.unwrap_or_else(|| "The agent is not running.".to_owned())),
                        Some("Start again"),
                    )
                }
            },
        };
        let theme = Theme::of(cx).clone();
        let id = self.session;
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(
                self.terminal
                    .clone()
                    .map(|terminal| div().flex_1().min_h_0().child(terminal)),
            )
            .children(said.map(|said| {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(20.))
                    .py(px(10.))
                    .text_style(TextStyle::Body)
                    .text_color(theme.text_muted)
                    .child(div().flex_1().min_w_0().child(said))
                    .children(start.filter(|_| chat.reached).map(|label| {
                        theme
                            .button(label, ButtonStyle::Prominent, None)
                            .control_size(ControlSize::Small)
                            .id("restart-terminal")
                            .flex_none()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.restarting = true;
                                this.workspace
                                    .update(cx, |workspace, cx| workspace.restart_terminal(id, cx));
                            }))
                    }))
            }))
            .into_any_element()
    }

    /// Every hit of the pane's find in the session.
    fn found(&self, cx: &App) -> Hits {
        let workspace = self.workspace.read(cx);
        let Some(chat) = workspace.session(self.session, cx) else {
            return Hits::default();
        };
        if let Some((revision, hits)) = &*self.found.borrow()
            && *revision == chat.revision
        {
            return hits.clone();
        }
        let hits = match self.find.query() {
            Some(query) => Rc::new(hits(&chat.items, &query)),
            None => Hits::default(),
        };
        self.found.replace(Some((chat.revision, hits.clone())));
        hits
    }

    /// The turn the selection is in, from 0.
    pub(crate) fn selected_turn(&self, cx: &App) -> Option<usize> {
        let workspace = self.workspace.read(cx);
        self.state
            .selected_turn(workspace.session(self.session, cx)?)
    }

    /// What is selected, as it would be pasted.
    pub(crate) fn copied(&self, cx: &App) -> Option<String> {
        let workspace = self.workspace.read(cx);
        self.state.copied(workspace.session(self.session, cx)?)
    }

    /// Follow a held press to `position`, and scroll the stream while it is
    /// past the top or bottom edge.
    fn drag(&mut self, position: bezel::gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.state.drag = Some(position);
        if self.state.edge_scroll.is_some() || self.state.edge_step() == 0. {
            return;
        }
        let task = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(EDGE_SCROLL_TICK).await;
                let more = view.update(cx, |view, cx| {
                    let more = view.state.edge_scroll_tick();
                    cx.notify();
                    more
                });
                if !more.unwrap_or(false) {
                    return;
                }
            }
        });
        self.state.edge_scroll = Some(task);
    }
}

impl Searchable for SessionView {
    fn set_find(&mut self, find: Find, cx: &mut Context<Self>) {
        if find.query().is_none() {
            self.state.find_current = None;
        }
        self.find = find;
        self.found.take();
        cx.notify();
    }

    fn hits(&self, cx: &App) -> usize {
        self.found(cx).len()
    }

    fn reveal_hit(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let Some(chat) = workspace.session(self.session, cx) else {
            return;
        };
        let hits = self.found(cx);
        let hit = self.find.current(hits.len()).map(|ix| hits[ix]);
        let rows = Rows::of(chat, &self.state, true);
        self.state.show_find(rows, hit);
        cx.notify();
    }
}

impl Render for SessionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.state
            .selection
            .clear_on_blur(window, cx, |view: &mut Self| &mut view.state.selection);
        let id = self.session;
        let chat = self.workspace.read(cx).session_entity(id).cloned();
        self.watch.set(&chat, cx);
        if let Some(chat) = &chat
            && chat.read(cx).mode == Mode::Terminal
        {
            self.follow_terminal(chat, window, cx);
            return self.terminal_body(chat.read(cx), cx);
        }
        // In front of a pane, a turn that ended is seen.
        if let Some(chat) =
            chat.filter(|chat| matches!(self.drawn, Drawn::Pane) && chat.read(cx).review)
        {
            cx.defer(move |cx| {
                chat.update(cx, |chat, cx| {
                    chat.review = false;
                    cx.notify();
                })
            });
        }
        let epoch = self
            .workspace
            .read(cx)
            .session(id, cx)
            .map(|chat| chat.epoch);
        let Some(epoch) = epoch else {
            return div().flex_1().into_any_element();
        };
        // The session's items were replaced: everything held is keyed by
        // where they used to be.
        if epoch != self.epoch {
            self.state = State::default();
            self.epoch = epoch;
        }
        let view = cx.entity().downgrade();
        let workspace = self.workspace.clone();
        let (root, pane, drawn) = (self.root.clone(), self.pane.clone(), self.drawn);
        let find = match drawn {
            Drawn::Pane => self.find.query(),
            _ => None,
        };
        let width = self.width.get();
        let state = &self.state;
        let chat = workspace.read(cx).session_entity(id).cloned();
        let workspace = workspace.downgrade();
        let body = chat.map(|chat| {
            chat.update(cx, |chat, cx| {
                let hold = Hold {
                    state,
                    view,
                    workspace,
                };
                match drawn {
                    Drawn::Excerpt { from, to } => excerpt(chat, &hold, from, to, window, cx),
                    _ => {
                        let queued_root = root.clone();
                        let queued = move |window: &mut Window, cx: &mut bezel::gpui::App| {
                            if drawn != Drawn::Pane {
                                return None;
                            }
                            let pane = pane.clone();
                            queued_root
                                .update(cx, |root, cx| {
                                    root.queue(id, pane.as_ref(), window, cx)
                                        .map(IntoElement::into_any_element)
                                })
                                .ok()
                                .flatten()
                        };
                        let rewind = move |at, window: &mut Window, cx: &mut bezel::gpui::App| {
                            let _ = root.update(cx, |root, cx| root.ask_rewind(id, at, window, cx));
                        };
                        render(chat, &hold, find, width, queued, rewind, drawn, window, cx)
                    }
                }
            })
        });
        let body = body.unwrap_or_else(|| div().into_any_element());
        match drawn {
            Drawn::Pane => {
                let measured = self.width.clone();
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(body)
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let width = f32::from(bounds.size.width);
                                if measured.replace(width) != width {
                                    window.request_animation_frame();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .into_any_element()
            }
            Drawn::Nested | Drawn::Attached => div()
                .id(SharedString::from(format!(
                    "session-card-transcript-{}",
                    id.id
                )))
                .relative()
                .flex_1()
                .min_h_0()
                // The transcript's wheel stops here, at its ends too, so what
                // is under it does not scroll with it.
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .child(body)
                .into_any_element(),
            Drawn::Excerpt { .. } => body,
        }
    }
}

/// The transcript of one session, rendered from the model that owns it —
/// expanding a work section or a tool's output writes back through the view.
#[allow(clippy::too_many_arguments)]
fn render(
    chat: &ChatSession,
    hold: &Hold,
    find: Option<Query>,
    pane_width: f32,
    queued: impl Fn(&mut Window, &mut bezel::gpui::App) -> Option<AnyElement> + 'static,
    rewind: impl Fn(usize, &mut Window, &mut bezel::gpui::App) + 'static,
    drawn: Drawn,
    _window: &mut Window,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let id = chat.session;
    let state = hold.state;
    state.find.replace(find);
    let rows = Rc::new(Rows::of(chat, state, true));
    let nested = matches!(drawn, Drawn::Nested | Drawn::Attached);
    let attached = drawn == Drawn::Attached;
    let pane = drawn == Drawn::Pane;
    let list = state.list.clone();
    // The row before the first one that changed: the room it keeps under
    // itself, and a tool row's box, answer to the row after it.
    let before = {
        let held = state.rows.borrow();
        held.rows
            .iter()
            .zip(&rows.rows)
            .take_while(|(was, is)| was == is)
            .count()
            .checked_sub(1)
    };
    list.sync(rows.rows.clone());
    // The rows on screen, the row an update streams into, and the tail under
    // it. Every other row keeps the height it was measured at.
    let last = rows.rows.len().saturating_sub(2);
    for ix in list
        .visible_range()
        .chain(before)
        .chain(last..rows.rows.len())
    {
        if let Some(key) = rows.rows.get(ix) {
            list.invalidate(key);
        }
    }
    *state.rows.borrow_mut() = rows.clone();
    let selected_row = state
        .selection
        .held()
        .and_then(|(item, _)| Some((rows.row_of(item)?, item)));
    let previous_focus = state.focused_row.replace(selected_row);
    if previous_focus != selected_row {
        if let Some((index, _)) = previous_focus.filter(|(ix, _)| *ix < rows.rows.len()) {
            list.focus_item(index, None);
        }
        if let Some((index, item)) = selected_row {
            list.focus_item(index, state.selection.focus_of(item));
        }
    }
    let footer_height = match attached {
        true => px(0.),
        false => {
            state.footer_height.get().max(px(root::composer_height())) + px(root::COMPOSER_BOTTOM)
        }
    };
    list.set_end_inset(footer_height);
    let view = hold.view.clone();
    let visible_view = view.clone();
    let edge_view = view.clone();
    let rewind: Rewind = Rc::new(rewind);
    let (listed, visible_rows) = (rows.clone(), rows.clone());
    let virtual_content = list.render(
        move |index, window, cx| {
            if listed.rows.get(index) == Some(&Row::Tail) {
                return content_row(
                    div()
                        .children(queued(window, cx))
                        .h_auto()
                        .px(px(24.))
                        .pb(px(PAD) + footer_height),
                )
                .into_any_element();
            }
            let mut draw = |cx: &mut bezel::gpui::App| {
                view.update(cx, |this, cx| {
                    let workspace = this.workspace.clone();
                    let hold = Hold {
                        state: &this.state,
                        view: cx.entity().downgrade(),
                        workspace: workspace.downgrade(),
                    };
                    let Some(chat) = workspace.read(cx).session_entity(id).cloned() else {
                        return Empty.into_any_element();
                    };
                    chat.update(cx, |chat, cx| {
                        let last =
                            listed.turn.get(index).map(|turn| turn + 1) == Some(listed.turns.len());
                        content_row(
                            div()
                                .relative()
                                .px(px(24.))
                                .when(index == 0, |row| row.pt(px(PAD)))
                                .child(block(
                                    chat,
                                    &hold,
                                    &listed,
                                    index,
                                    last.then(|| rewind.clone()),
                                    window,
                                    cx,
                                )),
                        )
                        .into_any_element()
                    })
                })
                .unwrap_or_else(|_| Empty.into_any_element())
            };
            match nested {
                true => crate::view::kit::link::nested(cx, draw),
                false => draw(cx),
            }
        },
        move |range, window, cx| {
            let items = visible_rows.items_near(range);
            let _ = visible_view.update(cx, |view, cx| {
                view.state.selection.retain(|ix| items.contains(ix));
                view.state
                    .parsed
                    .borrow_mut()
                    .retain(|ix, _| items.contains(ix));
                view.state.galleries.borrow_mut().retain(|ix, gallery| {
                    items.contains(ix) || gallery.read(cx).is_preview_open(cx)
                });
            });
            window.request_animation_frame();
        },
    );
    let transcript = div()
        .flex_1()
        .min_h_0()
        .relative()
        .flex()
        // The list owns the scrollbar, so only its rows constrain content width.
        .child(follow::viewport(&list.state, virtual_content))
        // Registered in the paint phase: a drag past the stream is off every
        // hitbox in it.
        .children(state.selection.pressing().then(|| {
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let view = edge_view.clone();
                    window.on_mouse_event(
                        move |event: &bezel::gpui::MouseMoveEvent, phase, _, cx| {
                            if phase != bezel::gpui::DispatchPhase::Bubble
                                || event.pressed_button != Some(bezel::gpui::MouseButton::Left)
                            {
                                return;
                            }
                            let _ = view.update(cx, |view, cx| view.drag(event.position, cx));
                        },
                    );
                },
            )
            .absolute()
            .size_0()
        }))
        .children(pane.then(|| {
            rail(
                chat,
                hold,
                &rows,
                px(rail_room(pane_width)),
                Some({
                    let workspace = hold.workspace.clone();
                    Rc::new(move |from, to, _: &mut Window, cx: &mut bezel::gpui::App| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            workspace.copy_turn_link(id, from, to, cx)
                        });
                    }) as OnLink
                }),
                _window,
                cx,
            )
        }))
        .into_any_element();
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .children(chat.fork.as_ref().map(|fork| {
            let source = fork.session.clone();
            let theme = Theme::of(cx).clone();
            div()
                .id("fork-origin")
                .self_start()
                .px(px(24.))
                .pt(px(8.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(format!(
                    "Forked from {}",
                    if fork.title.is_empty() {
                        "session"
                    } else {
                        &fork.title
                    }
                ))
                .cursor_pointer()
                .hover(|link| link.text_color(theme.text))
                .on_click({
                    let workspace = hold.workspace.clone();
                    move |_, _, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            if let Some(id) = workspace
                                .session_by_key(&source, cx)
                                .map(|chat| chat.session)
                            {
                                workspace.select_session(id, cx);
                            }
                        });
                    }
                })
                .into_any_element()
        }))
        .child(transcript)
        .children(state.preview.borrow().clone())
        .into_any_element()
}

/// Turns `from..to` of a session (0-based, clipped to what it holds), drawn
/// in a column without the list, the rail or a composer under them.
fn excerpt(
    chat: &ChatSession,
    hold: &Hold,
    from: usize,
    to: usize,
    window: &mut Window,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let rows = Rows::of(chat, hold.state, false);
    let to = to.min(rows.turns.len());
    let from = from.min(to);
    let shown = (0..rows.rows.len()).filter(|at| (from..to).contains(&rows.turn[*at]));
    crate::view::kit::link::enter_nested(cx);
    let drawn = div()
        .flex()
        .flex_col()
        .px(px(24.))
        .py(px(PAD))
        .children(
            shown
                .map(|at| block(chat, hold, &rows, at, None, window, cx))
                .collect::<Vec<_>>(),
        )
        .into_any_element();
    crate::view::kit::link::leave_nested(cx);
    drawn
}

fn content_row(content: impl IntoElement) -> bezel::gpui::Div {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(CONTENT_MAX_WIDTH)).child(content))
}

#[derive(Clone, Copy)]
struct RailSelection {
    turn: usize,
    offset: Option<bezel::gpui::ListOffset>,
}

/// The turn the reading mark stands on: the first of the run the pane is
/// showing, or the one a press on the rail asked for while the list has not
/// moved off it since.
///
/// Taken from the run, so the reading mark is always one of the lit ones. The
/// last turn reads only once the pane has scrolled far enough for it to head
/// the run; following the tail does not put it there.
fn reading_turn(
    list: &bezel::ui::list::VariableList<Row>,
    count: usize,
    showing: &Range<usize>,
    selection: &Cell<Option<RailSelection>>,
) -> usize {
    if let Some(selected) = selection.get() {
        let current = list.state.logical_scroll_top();
        if selected.turn < count
            && selected.offset.is_none_or(|offset| {
                offset.item_ix == current.item_ix && offset.offset_in_item == current.offset_in_item
            })
        {
            return selected.turn;
        }
        selection.set(None);
    }
    showing.start.min(count.saturating_sub(1))
}

/// The run of turns on screen, walked from the list's own measurements: the
/// turns of the row it is scrolled to, and of every row after it that starts
/// above the composer.
///
/// A row counts for as little as a sliver of itself.
///
/// `inset` is the composer band, taken off the foot: a turn behind it is
/// painted and covered, and a mark lit for it says the pane is showing
/// something it is not. It is the band's own height and nothing more, so a row
/// reaching a pixel above the glass is on screen.
///
/// The scroll top is the first row on screen in both scroll modes. A list
/// following its tail enters layout anchored past its own end, and the
/// backward fill that puts rows on screen writes the row it reached back —
/// see `ListAlignment::Top` in gpui's list.
fn visible_turns(
    list: &bezel::ui::list::VariableList<Row>,
    rows: &Rows,
    inset: Pixels,
) -> Range<usize> {
    // Every row but the tail.
    let count = rows.rows.len().saturating_sub(1);
    let floor = list.state.viewport_bounds().bottom() - inset;
    let start = list.state.logical_scroll_top().item_ix.min(count);
    let mut end = start;
    while end < count {
        match list.state.bounds_for_item(end) {
            Some(bounds) if bounds.top() < floor => end += 1,
            _ => break,
        }
    }
    rows.turns_of(start..end)
}

/// How far the column of marks is moved off centre, so that the turn being
/// read stays inside the rail's opening.
///
/// The column is centred in `room` whatever its length, so the shift is
/// measured from there: zero while every mark fits, and clamped at either end
/// of a longer column, where the first and last marks sit against the top and
/// bottom of the opening rather than in its middle. A `room` of zero — the
/// pane before its first layout — leaves the column centred.
fn rail_shift(count: usize, at: usize, room: Pixels) -> Pixels {
    let step = px(MARK_THICK + 2. * MARK_PAD);
    let total = step * count as f32;
    if total <= room || room <= px(0.) {
        return px(0.);
    }
    let above = (step * (at as f32 + 0.5) - room / 2.).clamp(px(0.), total - room);
    (total - room) / 2. - above
}

fn rail_room(pane_width: f32) -> f32 {
    ((pane_width - CONTENT_MAX_WIDTH) / 2.).max(0.)
}

/// What copying a range's link does: given the turns, from 1.
pub(crate) type OnLink = Rc<dyn Fn(usize, usize, &mut Window, &mut bezel::gpui::App)>;

/// The menu over a range of turns shift-clicked on the rail.
fn range_menu<V: 'static>(
    hold: &Hold,
    link: OnLink,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let (from, to) = hold.state.rail_range.get()?;
    let label = match from == to {
        true => format!("Copy link to turn {}", from + 1),
        false => format!("Copy link to turns {}–{}", from + 1, to + 1),
    };
    let items = vec![bezel::ui::menu::Item::action(label).with_icon(icons::text::Link)];
    let shown = items.clone();
    let theme = Theme::of(cx).clone();
    let (range, cursor) = (
        hold.state.rail_range.clone(),
        hold.state.range_cursor.clone(),
    );
    let card = bezel::ui::menu::card(
        &theme,
        "rail-range",
        &items,
        &hold.state.range_cursor.borrow(),
        None,
        window,
        cx,
        move |_: &mut V, hit, window, cx| {
            match hit {
                bezel::ui::menu::Hit::Point(path) => {
                    cursor.borrow_mut().point_at(&shown, &path);
                }
                bezel::ui::menu::Hit::Choose(_) => {
                    // Out of this handler first: the view it runs in may be
                    // the one the link writes to.
                    let link = link.clone();
                    window.defer(cx, move |window, cx| link(from + 1, to + 1, window, cx));
                    range.set(None);
                }
                bezel::ui::menu::Hit::Dismiss => range.set(None),
            }
            cx.notify();
        },
    );
    Some(bezel::ui::popover::anchored_menu_below(
        "rail-range-menu",
        card.into_any_element(),
        None,
    ))
}

/// One clickable mark per turn, with its question as the tooltip.
fn rail<V: 'static>(
    chat: &protocol::session::State,
    hold: &Hold,
    rows: &Rc<Rows>,
    room: Pixels,
    link: Option<OnLink>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    // The marks' padding reaches toward the text, so it comes off the room
    // before bezel is asked: a hitbox over the prose would swallow presses
    // meant for it.
    let turns = &rows.turns;
    if turns.is_empty() || !scroll::rail_fits(room - px(2. * MARK_PAD)) {
        return Empty.into_any_element();
    }
    let handle = hold.state.list.clone();
    let count = turns.len();
    let selection = hold.state.rail_selection.clone();
    let range = hold.state.rail_range.get();
    let inset = hold
        .state
        .footer_height
        .get()
        .max(px(root::composer_height()))
        + px(root::COMPOSER_BOTTOM);
    // Taken by the canvas below on the frame before — see [`State::showing`].
    let shown = hold.state.showing.clone();
    let showing = shown.borrow().clone();
    let at = reading_turn(&handle, count, &showing, &selection);
    // The pane's height, which the marks are placed against: it is unknown
    // until the list has laid out once, so the canvas below watches it too.
    let height = handle.state.viewport_bounds().size.height;
    let room = height - px(2. * RAIL_PAD);
    let column = div()
        .relative()
        .top(rail_shift(count, at, room))
        .flex()
        .flex_col()
        .items_center()
        .flex_none();
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(RAIL_INSET))
        .py(px(RAIL_PAD))
        .flex()
        .flex_col()
        .items_center()
        .child({
            let listed = rows.clone();
            canvas(
                move |_, window, _| {
                    // Capture the actual position after a tick jump is clamped by layout.
                    if let Some(mut selected) = selection.get()
                        && selected.offset.is_none()
                    {
                        selected.offset = Some(handle.state.logical_scroll_top());
                        selection.set(Some(selected));
                    }
                    // The list has laid out by now, so its rows answer for
                    // their bounds again.
                    let run = visible_turns(&handle, &listed, inset);
                    let moved = *shown.borrow() != run;
                    if moved {
                        *shown.borrow_mut() = run;
                    }
                    if moved || handle.state.viewport_bounds().size.height != height {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
        })
        // The opening is its own element so that a column longer than it is
        // cut off at the padding rather than painted through it.
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(column.children(turns.iter().enumerate().map(|(ix, turn)| {
                    // A turn opens on a question, except the leading chunk of a
                    // session — which is whatever arrived before the first one, and has
                    // nothing to name itself with.
                    let asked = match chat.items.get(turn.range.start) {
                        Some(ChatItem::User(text)) => {
                            Some(SharedString::from(clip(text, ASKED_MAX)))
                        }
                        _ => None,
                    }
                    .filter(|asked| !asked.is_empty());
                    let handle = hold.state.list.clone();
                    let first = rows.first[ix];
                    let selection = hold.state.rail_selection.clone();
                    let in_range = range.is_some_and(|(from, to)| (from..=to).contains(&ix));
                    let menu = link
                        .clone()
                        .filter(|_| range.map(|(_, to)| to) == Some(ix))
                        .and_then(|link| range_menu(hold, link, window, cx));
                    let held = hold.state.rail_range.clone();
                    let view = hold.view.clone();
                    div()
                        .id(("rail-mark", ix))
                        // Padding provides the hitbox and gap; the tone is what the
                        // mark says — see [`MARK_READING`].
                        .p(px(MARK_PAD))
                        .cursor_pointer()
                        .when_some(asked, |mark, asked| {
                            mark.with_tooltip(move |window, cx| {
                                Tooltip::text(asked.clone(), window, cx)
                            })
                        })
                        .on_click(move |event, _, cx| {
                            // GitHub's line numbers: shift extends from the
                            // turn being read to this one, and the range opens
                            // a menu.
                            if event.modifiers().shift {
                                held.set(Some((at.min(ix), at.max(ix))));
                                view.update(cx, |_, cx| cx.notify()).ok();
                                return;
                            }
                            selection.set(Some(RailSelection {
                                turn: ix,
                                offset: None,
                            }));
                            handle.scroll_to(first);
                            if ix + 1 == count {
                                handle.state.set_follow_mode(bezel::gpui::FollowMode::Tail);
                            }
                            held.set(None);
                            view.update(cx, |_, cx| cx.notify()).ok();
                        })
                        .relative()
                        .children(menu)
                        .child(div().w(px(MARK)).h(px(MARK_THICK)).rounded_full().bg(ink(
                            if ix == at || in_range {
                                MARK_READING
                            } else if showing.contains(&ix) {
                                MARK_VISIBLE
                            } else {
                                MARK_AWAY
                            },
                        )))
                }))),
        )
        .into_any_element()
}

/// What the last message's edit button runs, given that message's item.
type Rewind = Rc<dyn Fn(usize, &mut Window, &mut bezel::gpui::App)>;

/// The row at `at` of `rows`, with the room it keeps from the rows around it.
/// `rewind` is there on the last turn's question only.
fn block(
    chat: &ChatSession,
    hold: &Hold,
    rows: &Rows,
    at: usize,
    rewind: Option<Rewind>,
    window: &mut Window,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let theme = Theme::of(cx).clone();
    let Some(&row) = rows.rows.get(at) else {
        return Empty.into_any_element();
    };
    let turn = rows.turn[at];
    let opens = rows.first.get(turn) == Some(&at);
    let running = rows.running && turn + 1 == rows.turns.len();
    let drawn = match row {
        Row::Asked(first) => match chat.items.get(first) {
            Some(ChatItem::User(text)) => asked(chat, hold, first, text, turn, rewind, window, cx),
            _ => Empty.into_any_element(),
        },
        Row::Said(ix) => match &chat.items[ix] {
            ChatItem::Agent(text) => prose(chat, hold, ix, text, window, cx),
            ChatItem::Notice { text, .. } => div()
                .opacity(0.65)
                .child(prose(chat, hold, ix, text, window, cx))
                .into_any_element(),
            ChatItem::Process { command, output } => {
                let (command, output) = (command.clone(), output.clone());
                process(hold, ix, &command, &output, cx)
            }
            _ => div().into_any_element(),
        },
        Row::App(ix) => match &chat.items[ix] {
            ChatItem::App(call) => {
                let open = rows.rows.get(at + 1) == Some(&Row::Page(ix));
                app_header(hold, ix, call, open, cx)
            }
            _ => Empty.into_any_element(),
        },
        Row::Page(ix) => match &chat.items[ix] {
            ChatItem::App(call) => page(chat, hold, ix, call, window, cx),
            _ => Empty.into_any_element(),
        },
        Row::Work(start) => {
            let span = rows.spans[at].clone();
            let steps = chat.items[span.clone()]
                .iter()
                .filter(|item| matches!(item, ChatItem::Tool { .. }))
                .count();
            let open = rows.rows.get(at + 1) == Some(&Row::Step(start));
            work_header(hold, chat.streaming, start, steps, open, cx)
        }
        Row::Step(ix) => {
            let first = rows.rows.get(at - 1) == Some(&Row::Work(ix));
            let is_tool = |row: Option<&Row>| match row {
                Some(Row::Step(ix)) => matches!(chat.items[*ix], ChatItem::Tool { .. }),
                _ => false,
            };
            let boxed = is_tool(Some(&row));
            let (after, before) = (
                is_tool(rows.rows.get(at - 1)),
                is_tool(rows.rows.get(at + 1)),
            );
            let step = match &chat.items[ix] {
                ChatItem::Thinking { text, .. } => thought(hold, ix, text, cx),
                ChatItem::Tool { .. } => {
                    tool_box(tool(chat, hold, ix, cx), !after, !before, &theme)
                }
                _ => div().into_any_element(),
            };
            // The step's gap to the one above is inside the run's rule, so the
            // rule runs unbroken down the run; the run's own gap is outside it.
            return div()
                .when(first, |row| row.pt(px(10.)))
                .when(rows.ends_turn(at), |row| row.pb(px(28.)))
                .child(
                    div()
                        .ml(px(10.))
                        .pl(px(12.))
                        .border_l_1()
                        .border_color(theme.border)
                        .when(!first && !(boxed && after), |row| row.pt(px(8.)))
                        .child(step),
                )
                .into_any_element();
        }
        Row::Tail => Empty.into_any_element(),
    };
    // A question with nothing after it yet, in the turn in flight: the word
    // and the orb stand under it, keeping the turn's room under themselves.
    let waiting = (running && rows.ends_turn(at) && matches!(row, Row::Asked(_)))
        .then(|| working(chat, hold, rows.turns[turn].range.start, window, cx));
    div()
        // A column, which the question's bubble stands at the end of.
        .when(matches!(row, Row::Asked(_)), |row| row.flex().flex_col())
        .when(!opens, |drawn| {
            drawn.pt(px(if matches!(row, Row::Page(_)) { 4. } else { 10. }))
        })
        .when(rows.ends_turn(at) && waiting.is_none(), |row| {
            row.pb(px(28.))
        })
        .child(drawn)
        .children(waiting.map(|waiting| div().pt(px(28.)).child(waiting)))
        .into_any_element()
}

/// What an app's page is called and whose it is, and a chevron to fold it.
fn app_header(
    hold: &Hold,
    ix: usize,
    call: &AppCall,
    open: bool,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let theme = Theme::of(cx).clone();
    let label = div()
        .min_w_0()
        .flex()
        .gap(px(6.))
        .child(div().min_w_0().truncate().child(call.title.clone()))
        .child(
            div()
                .flex_none()
                .text_color(theme.text_faint)
                .child(call.server.clone()),
        );
    let view = hold.view.clone();
    fold_header(("app", ix), label, open, &theme)
        .on_click(move |_, _, cx| {
            view.update(cx, |view, cx| {
                view.state.set_app_open(ix, !open);
                cx.notify();
            })
            .ok();
        })
        .into_any_element()
}

/// The page of an app's call.
fn page(
    chat: &ChatSession,
    hold: &Hold,
    ix: usize,
    call: &AppCall,
    window: &mut Window,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let mut pages = hold.state.pages.borrow_mut();
    let (frame, _) = pages.entry(ix).or_insert_with(|| {
        let id = chat.session;
        let frame = cx.new(|cx| {
            let source = Source {
                machine: id.machine,
                session: Some(id.id),
                project: Some(chat.cwd.clone()),
                call: call.clone(),
            };
            AppFrame::new(source, Fit::Column, cx)
        });
        let (view, workspace) = (hold.view.clone(), hold.workspace.clone());
        let heard = window.subscribe(&frame, cx, move |_, event, _, cx| match event {
            FrameEvent::Scrolled(by) => {
                view.update(cx, |view, cx| {
                    view.state.scroll_by(*by);
                    cx.notify();
                })
                .ok();
            }
            FrameEvent::Asked => {
                view.update(cx, |view, cx| {
                    view.state.set_app_open(ix, true);
                    cx.notify();
                })
                .ok();
            }
            FrameEvent::Said(text) => {
                workspace
                    .update(cx, |workspace, cx| workspace.send(id, text.clone(), cx))
                    .ok();
            }
        });
        (frame, heard)
    });
    frame.clone().into_any_element()
}

/// A turn's question: the user's bubble, and the buttons under it. `turn` is
/// its turn, from 0.
#[allow(clippy::too_many_arguments)]
fn asked(
    chat: &ChatSession,
    hold: &Hold,
    first: usize,
    text: &str,
    turn: usize,
    rewind: Option<Rewind>,
    window: &mut Window,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let theme = Theme::of(cx).clone();
    let Parsed { doc, images, .. } = hold.state.parsed(chat.items.get(first), first, text);
    let gallery = (!images.is_empty()).then(|| {
        hold.state
            .galleries
            .borrow_mut()
            .entry(first)
            .or_insert_with(|| {
                let workspace = hold.workspace.clone();
                cx.new(|cx| gallery::Gallery::new(images.to_vec(), &chat.cwd, workspace, cx))
            })
            .clone()
    });
    let group = SharedString::from(format!("user-message-{}-{first}", chat.id));
    let fork_group = SharedString::from(format!("fork-message-{}-{first}", chat.id));
    let copy_group = SharedString::from(format!("copy-message-{}-{first}", chat.id));
    let caption_size = TextStyle::Caption.painted();
    let button_size = px(caption_size * 2.);
    let copied = text.to_owned();
    let id = chat.session;
    let copy_done = hold.state.copy_feedback.contains_key(&first);
    let timestamp = chat
        .sent_at
        .get(&first)
        .and_then(|seconds| stamp::clock(u128::from(*seconds) * 1000));
    div()
        .group(group.clone())
        .self_end()
        .max_w(px(440.))
        .when(gallery.is_some(), |row| row.w(px(440.)).max_w_full())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            bubble::bubble(&theme)
                .when(gallery.is_some(), |bubble| bubble.w_full())
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(!doc.blocks.is_empty(), |bubble| {
                    bubble.child(prose(chat, hold, first, text, window, cx))
                })
                .children(gallery),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(caption_size))
                .pr(px(6.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_faint)
                // Reserve the row so hovering does not move the conversation.
                .invisible()
                .group_hover(group, |row| row.visible())
                .children(timestamp.map(|text| {
                    div()
                        .h(button_size)
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(text)
                }))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(caption_size * 0.2))
                        .children(rewind.map(|rewind| {
                            let edit_group =
                                SharedString::from(format!("edit-message-{}-{first}", id.id));
                            div()
                                .id(("edit-user-message", first))
                                .group(edit_group.clone())
                                .size(button_size)
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .with_tooltip(|window, cx| {
                                    Tooltip::text("Edit message", window, cx)
                                })
                                .on_click(move |_, window, cx| rewind(first, window, cx))
                                .child(
                                    theme
                                        .icon_at(TextStyle::Caption, icons::text::Pencil)
                                        .text_color(theme.text_muted)
                                        .group_hover(edit_group, |icon| {
                                            icon.text_color(theme.text)
                                        }),
                                )
                        }))
                        .child({
                            let link_group =
                                SharedString::from(format!("link-message-{}-{first}", id.id));
                            let turn = turn + 1;
                            div()
                                .id(("link-user-message", first))
                                .group(link_group.clone())
                                .size(button_size)
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .with_tooltip(|window, cx| {
                                    Tooltip::text("Copy link to turn", window, cx)
                                })
                                .on_click({
                                    let workspace = hold.workspace.clone();
                                    move |_, _, cx| {
                                        let _ = workspace.update(cx, |workspace, cx| {
                                            workspace.copy_turn_link(id, turn, turn, cx)
                                        });
                                    }
                                })
                                .child(
                                    theme
                                        .icon_at(TextStyle::Caption, icons::text::Link)
                                        .text_color(theme.text_muted)
                                        .group_hover(link_group, |icon| {
                                            icon.text_color(theme.text)
                                        }),
                                )
                        })
                        .child(
                            div()
                                .id(("fork-user-message", first))
                                .group(fork_group.clone())
                                .size(button_size)
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .with_tooltip(|window, cx| {
                                    Tooltip::text("Fork session from here", window, cx)
                                })
                                .on_click({
                                    let workspace = hold.workspace.clone();
                                    move |_, _, cx| {
                                        let _ = workspace.update(cx, |workspace, cx| {
                                            workspace.fork_session(id, first, cx);
                                        });
                                    }
                                })
                                .child(
                                    theme
                                        .icon_at(TextStyle::Caption, icons::development::GitFork)
                                        .text_color(theme.text_muted)
                                        .group_hover(fork_group, |icon| {
                                            icon.text_color(theme.text)
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id(("copy-user-message", first))
                                .group(copy_group.clone())
                                .size(button_size)
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .with_tooltip(move |window, cx| {
                                    Tooltip::text(
                                        if copy_done { "Copied" } else { "Copy message" },
                                        window,
                                        cx,
                                    )
                                })
                                .on_click({
                                    let view = hold.view.clone();
                                    move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copied.clone(),
                                        ));
                                        view.update(cx, |view, cx| {
                                            let reset = cx.spawn(async move |view, cx| {
                                                cx.background_executor()
                                                    .timer(Duration::from_secs(2))
                                                    .await;
                                                let _ = view.update(cx, |view, cx| {
                                                    view.state.copy_feedback.remove(&first);
                                                    cx.notify();
                                                });
                                            });
                                            view.state.copy_feedback.insert(first, reset);
                                            cx.notify();
                                        })
                                        .ok();
                                    }
                                })
                                .child(
                                    theme
                                        .icon_at(
                                            TextStyle::Caption,
                                            if copy_done {
                                                icons::notifications::Check
                                            } else {
                                                icons::text::Copy
                                            },
                                        )
                                        .text_color(theme.text_muted)
                                        .group_hover(copy_group, |icon| {
                                            icon.text_color(theme.text)
                                        }),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

/// Work rather than answer: what the agent did, as against what it said.
fn interim(item: &ChatItem) -> bool {
    match item {
        ChatItem::Tool { .. } | ChatItem::Thinking { .. } => true,
        // Without a web view it is not drawn, and does not end the run.
        ChatItem::App(_) => !served::SHOWN,
        _ => false,
    }
}

/// A chevron and `label`, over what they open.
fn fold_header(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    open: bool,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .self_start()
        .max_w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(4.))
        .py(px(5.))
        .rounded(px(Theme::control_radius()))
        .cursor_pointer()
        .hover(|el| el.bg(theme.element_hover))
        .child(theme.disclosure(open))
        .child(
            div()
                .min_w_0()
                .text_style(TextStyle::Callout)
                .text_color(theme.text_muted)
                .child(label),
        )
}

/// How much happened, and a chevron to see it. `at` is the run's first item,
/// which is what its open state is keyed by.
fn work_header(
    hold: &Hold,
    running: bool,
    at: usize,
    steps: usize,
    open: bool,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let theme = Theme::of(cx).clone();
    let label = match steps {
        0 => "Thought".to_owned(),
        n => format!("Worked · {}", text::count(n, "step", "steps")),
    };
    fold_header(("work", at), label, open, &theme)
        .on_click({
            let view = hold.view.clone();
            move |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.state.work.entry(at).or_default().toggle(running);
                    cx.notify();
                })
                .ok();
            }
        })
        .into_any_element()
}

/// One tool call's row of the box adjacent calls share — the box boundary is
/// "is this a tool", so a thought between two calls breaks the box exactly
/// where it should. `top` and `bottom` say whether the row is at either end of
/// its box.
fn tool_box(row: AnyElement, top: bool, bottom: bool, theme: &Theme) -> AnyElement {
    let radius = px(Theme::panel_radius());
    div()
        .border_x_1()
        .border_t_1()
        .border_color(theme.border)
        .overflow_hidden()
        .when(top, |el| el.rounded_t(radius))
        .when(bottom, |el| el.rounded_b(radius).border_b_1())
        .child(row)
        .into_any_element()
}

/// One thought: a single clipped line, or the whole text once opened.
fn thought(hold: &Hold, ix: usize, text: &str, cx: &mut Context<ChatSession>) -> AnyElement {
    let theme = Theme::of(cx).clone();
    let open = hold.state.output.contains(&ix);
    let muted = theme.text_muted.opacity(0.7);
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .id(("thought", ix))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .px(px(4.))
                .py(px(2.))
                .rounded(px(Theme::control_radius()))
                .cursor_pointer()
                .hover(|el| el.bg(theme.element_hover))
                .text_style(TextStyle::Callout)
                .text_color(muted)
                .child(
                    icons::icon(icons::devices::Cpu)
                        .size(px(12.))
                        .flex_none()
                        .text_color(theme.text_faint),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(one_line(text))),
                )
                .child(div().flex_none().child(theme.disclosure(open)))
                .on_click({
                    let view = hold.view.clone();
                    move |_, _, cx| {
                        view.update(cx, |view, cx| {
                            if !view.state.output.insert(ix) {
                                view.state.output.remove(&ix);
                            }
                            cx.notify();
                        })
                        .ok();
                    }
                }),
        )
        .when(open, |el| {
            el.child(
                div()
                    .ml(px(9.))
                    .pl(px(12.))
                    .py(px(2.))
                    .border_l_1()
                    .border_color(theme.border)
                    .text_style(TextStyle::Callout)
                    .text_color(muted)
                    .child(SharedString::from(text.to_owned())),
            )
        })
        .into_any_element()
}

/// A tool's title, as a row one line tall can take it: the head that names the
/// call, the rest that truncates beside it, and the whole text when the one
/// line lost something — a shell script arrives as its own title, newlines and
/// all.
pub fn title(label: &str) -> (SharedString, Option<SharedString>, Option<SharedString>) {
    let label = label.trim();
    let line = one_line(label);
    let cut = line
        .char_indices()
        .nth(HEAD_MAX)
        .map_or(line.len(), |(at, _)| at);
    let head = line[..cut].find(char::is_whitespace).unwrap_or(cut);
    let (name, rest) = line.split_at(head);
    let rest = rest.trim();
    (
        SharedString::from(name.to_owned()),
        (!rest.is_empty()).then(|| SharedString::from(rest.to_owned())),
        (line != label || line.chars().count() > TITLE_MAX)
            .then(|| SharedString::from(label.to_owned())),
    )
}

/// One tool call, and what it printed.
fn tool(chat: &ChatSession, hold: &Hold, ix: usize, cx: &mut Context<ChatSession>) -> AnyElement {
    let theme = Theme::of(cx).clone();
    let ChatItem::Tool {
        kind,
        label,
        status,
        output,
        ..
    } = &chat.items[ix]
    else {
        return div().into_any_element();
    };
    let open = hold.state.output.contains(&ix);
    let failed = *status == ToolStatus::Failure;
    let meta = (*status == ToolStatus::Running).then(|| SharedString::from("running"));
    let (name, rest, full) = title(label);
    div()
        .child(
            theme
                .step_row(
                    tool_icon(*kind),
                    name,
                    rest,
                    meta,
                    failed,
                    (!output.is_empty() || full.is_some()).then_some(open),
                )
                .hover(|el| el.bg(theme.element_hover))
                .id(("tool", ix))
                .on_click({
                    let view = hold.view.clone();
                    move |_, _, cx| {
                        view.update(cx, |view, cx| {
                            if !view.state.output.insert(ix) {
                                view.state.output.remove(&ix);
                            }
                            cx.notify();
                        })
                        .ok();
                    }
                }),
        )
        // What the row could not hold, in the order it was read: the call
        // itself, then what it printed.
        .when_some(full.filter(|_| open), |el, full| {
            el.child(theme.step_output(("tool-title", ix), full))
        })
        .when(open && !output.is_empty(), |el| {
            el.child(theme.step_output(("tool-output", ix), output.clone()))
        })
        .into_any_element()
}

/// The agent process itself, and what it printed.
///
/// The same two elements a tool call gets, because it is the same thing to
/// read: something was executed, and this is what came back. Not folded in
/// with the tool calls, though — those belong to a turn and collapse with it,
/// and this belongs to the process the whole session is running on.
fn process(
    hold: &Hold,
    ix: usize,
    command: &str,
    output: &str,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    let theme = Theme::of(cx).clone();
    let open = hold.state.output.contains(&ix);
    let (name, rest, full) = title(command);
    div()
        .child(
            theme
                .step_row(
                    tool_icon(ToolKind::Execute),
                    name,
                    rest,
                    None,
                    false,
                    (!output.is_empty() || full.is_some()).then_some(open),
                )
                .hover(|el| el.bg(theme.element_hover))
                .id(("process", ix))
                .on_click({
                    let view = hold.view.clone();
                    move |_, _, cx| {
                        view.update(cx, |view, cx| {
                            if !view.state.output.insert(ix) {
                                view.state.output.remove(&ix);
                            }
                            cx.notify();
                        })
                        .ok();
                    }
                }),
        )
        .when_some(full.filter(|_| open), |el, full| {
            el.child(theme.step_output(("process-title", ix), full))
        })
        .when(open && !output.is_empty(), |el| {
            el.child(theme.step_output(
                ("process-output", ix),
                SharedString::from(output.to_owned()),
            ))
        })
        .into_any_element()
}

/// Which word a turn gets: the question's own hash.
///
/// Stable, because it has to be — a word rerolled per frame would be a spinner
/// made of text, and the transcript repaints every 120ms while a turn streams.
/// Not the turn's position, which was the first thing tried and which makes the
/// first turn of every session the first word in the list.
///
/// Hashing what was *asked* gets the variety a random pick would, and keeps it
/// for as long as the question is on screen.
fn verb(question: &str) -> &'static str {
    WORKING[orb::asked_hash(question) % WORKING.len()]
}

pub fn working_word(chat: &ChatSession) -> &'static str {
    let question = chat
        .items
        .iter()
        .rev()
        .find(|item| matches!(item, ChatItem::User(_)))
        .and_then(ChatItem::text)
        .unwrap_or_default();
    verb(question)
}

/// What the turn has cost so far, quieter than the word it follows. Absent
/// until there is something to say — a turn that has not been running a whole
/// second yet is not news.
fn spend(chat: &ChatSession, theme: &Theme) -> Option<AnyElement> {
    let mut parts = Vec::new();
    if let Some(elapsed) = chat.elapsed().filter(|elapsed| elapsed.as_secs() > 0) {
        parts.push(self::elapsed(elapsed));
    }
    // Only once it is worth a number. A turn opens on nothing spent, and
    // `0 tokens` is a fact about the clock rather than about the turn.
    if let Some(spent) = chat.spent().filter(|spent| *spent > 0) {
        parts.push(format!("{} tokens", tokens(spent)));
    }
    (!parts.is_empty()).then(|| {
        div()
            .text_style(TextStyle::Callout)
            .text_color(theme.text_faint.opacity(0.6))
            .child(format!("({})", parts.join(" · ")))
            .into_any_element()
    })
}

/// The turn in flight, while it has produced nothing to show yet. `at` is the
/// turn's first item — the question, which is what its word and its orb come
/// from.
fn working(
    chat: &ChatSession,
    hold: &Hold,
    at: usize,
    window: &mut Window,
    cx: &mut Context<ChatSession>,
) -> AnyElement {
    // The turn's age is drawn beside the orb, which may be still.
    Painter::from(window.current_view()).lease(1., CLOCK_LEASE, cx);
    let theme = Theme::of(cx).clone();
    let asked = chat
        .items
        .get(at)
        .and_then(ChatItem::text)
        .unwrap_or_default();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .pb(px(28.))
        .child(orb::Working {
            frame: hold.state.orb.clone(),
            ..orb::Working::of(chat)
        })
        .child(
            div()
                .text_style(TextStyle::Callout)
                .text_color(theme.text_faint)
                .child(format!("{}…", verb(asked))),
        )
        .children(spend(chat, &theme))
        .into_any_element()
}

#[cfg(test)]
#[path = "../../../tests/unit/transcript_turns.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/transcript_rail.rs"]
mod rail_tests;

#[cfg(test)]
#[path = "../../../tests/unit/transcript_virtual.rs"]
mod virtual_tests;

#[cfg(test)]
#[path = "../../../tests/unit/transcript_scrollbar.rs"]
mod scrollbar_tests;

#[cfg(test)]
#[path = "../../../tests/unit/transcript_links.rs"]
mod link_tests;
