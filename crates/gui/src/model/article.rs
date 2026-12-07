//! The window's hold on a project's articles: each as the runtime holds it
//! (`protocol::articles`), and for an open one the title field and the
//! document every pane's editor on it shares. Each edit the document makes is
//! sent to the runtime, which writes the files. The markdown is fetched from
//! the runtime, and lands as an `article::Event::Fetched` the workspace hands
//! to the article.

use crate::model::{
    cover, file_url,
    host::{Answered as _, Host},
    language,
    language::Grammars as _,
    project::Machine,
    workspace::Workspace,
};
use artifact::article::{
    self as layout,
    comments::{Author, Comment, Comments},
    properties::{CommentDisplay, Properties},
};
use bezel::{
    gpui::{App, AppContext as _, Context, Entity},
    ui::input::{Shape, TextField},
};
use editor::{Anchor, AnchorId, Document, DocumentEvent, Mode, SourceAnchor, SourceEdit};
use markdown::AppExt as _;
use protocol::{
    article::{Change, Cover, Edit, Held},
    articles,
};
use std::{
    cell::{Cell, OnceCell},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

/// What a document with no title is shown as.
pub const UNNAMED: &str = "Untitled";

/// Claimed on the title field, so `enter` there moves to the body and stays a
/// newline in every other field.
pub const TITLE_CONTEXT: &str = "CydoniaArticleTitle";

/// An article's markdown as the runtime holds it, and the bytes each of its
/// blocks was parsed from — what a reference to part of it resolves against.
#[derive(Default)]
pub struct Disk {
    pub text: String,
    /// One per block, in order, partitioning `text` — see
    /// [`markdown::ParsedDoc::block_ranges`].
    pub blocks: Vec<Range<usize>>,
}

pub struct Article {
    pub number: Option<u64>,
    /// What the runtime names it by.
    pub id: String,
    /// Where its document is. What the app tells articles apart by.
    pub path: PathBuf,
    /// The machine of the project it is in.
    machine: Machine,
    /// The directory of the project it is in, as the runtime names it.
    project: PathBuf,
    /// The picture above the document, if it has been given one.
    pub cover: Option<PathBuf>,
    /// What the document is called, as the runtime last said.
    pub title: String,
    /// The title's field, once the article has been opened.
    pub field: Option<Entity<TextField>>,
    /// The document every pane's editor on this article shares, once it has
    /// been opened.
    pub document: Option<Entity<Document>>,
    /// Which form the document opens in: the one it was last in, while no
    /// document is held.
    mode: Mode,
    /// The markdown as last sent to the runtime, while the document is held.
    sent: String,
    /// Whether the document is made when the fetch awaited lands.
    opening: bool,
    /// The markdown as the runtime last answered a fetch, while no document
    /// is held.
    fetched: Option<String>,
    /// Whether the markdown is to be fetched again before it is next read.
    due: Cell<bool>,
    /// The ticket of the fetch awaited. An answer carrying another is dropped.
    ticket: Cell<u64>,
    /// [`Disk`], filled when first asked for and emptied whenever the
    /// markdown changes.
    disk: OnceCell<Rc<Disk>>,
    /// How many words [`Article::sent`] holds, filled when first asked for
    /// and emptied with [`Article::disk`]. Read every frame the page is on.
    words: OnceCell<usize>,
    /// When the markdown was last written.
    pub touched: u128,
    pub created: Option<u128>,
    pub archived: bool,
    /// Set across the pane rather than in the reading column, and `None` for a
    /// page nobody has decided about — see [`Article::wide`].
    pub full_width: Option<bool>,
    /// How its margin shows its comments, and `None` for a page nobody has
    /// decided about — see [`Article::comments_shown`].
    pub comment_display: Option<CommentDisplay>,
    /// Its labels, normalised — see [`artifact::label`].
    pub labels: Vec<String>,
    /// The start of its body as plain text — see [`Article::preview`].
    preview: OnceCell<String>,
    /// The markdown another writer left on disk under a document with edits
    /// of its own not yet written, until the pane's notice is answered.
    pub stale: Option<String>,
    /// The notes in its margin, held against [`Article::sent`] while it is
    /// open.
    pub comments: Comments,
    /// The comment whose note is open, pressed in the margin or on its text.
    pub active_comment: Option<u64>,
    /// The comment whose note, or whose text, the pointer is over.
    pub hovered_comment: Option<u64>,
    /// The newest comment id the runtime has given.
    known_comment: u64,
    /// Whether a move of it was asked for and not yet answered.
    pub moving: bool,
}

impl Article {
    /// Article `held` of the project at `project` on `machine`.
    pub fn new(machine: Machine, project: &Path, held: Held) -> Self {
        let Properties {
            title,
            archived,
            full_width,
            comments,
            labels,
        } = held.properties;
        Self {
            number: held.number,
            path: layout::content(&layout::dir(project).join(&held.id)),
            machine,
            project: project.to_path_buf(),
            cover: held.cover.as_ref().and_then(file_url::to_path),
            title,
            touched: held.touched,
            created: held.created,
            archived,
            full_width,
            comment_display: comments,
            labels,
            preview: OnceCell::new(),
            id: held.id,
            field: None,
            document: None,
            mode: Mode::default(),
            sent: String::new(),
            opening: false,
            fetched: None,
            due: Cell::new(true),
            ticket: Cell::new(0),
            disk: OnceCell::new(),
            words: OnceCell::new(),
            stale: None,
            comments: Comments::default(),
            active_comment: None,
            hovered_comment: None,
            known_comment: 0,
            moving: false,
        }
    }

    /// Take `held`, the article as the runtime holds it now.
    pub fn adopt(&mut self, held: Held, cx: &mut App) {
        let Properties {
            title,
            archived,
            full_width,
            comments,
            labels,
        } = held.properties;
        self.number = held.number;
        self.cover = held.cover.as_ref().and_then(file_url::to_path);
        if self.touched != held.touched {
            self.due.set(true);
        }
        self.touched = held.touched;
        self.created = held.created;
        self.archived = archived;
        self.full_width = full_width;
        self.comment_display = comments;
        self.labels = labels;
        if self.title != title {
            self.title = title.clone();
            if let Some(field) = &self.field
                && *field.read(cx).content() != title
            {
                field.update(cx, |field, cx| field.set_content(title, cx));
            }
        }
    }

    /// Let go of the document of an archived article, its edits written by
    /// the runtime first.
    pub fn unload(&mut self, cx: &mut App) {
        if !self.archived || !(self.opening || self.document.is_some()) {
            return;
        }
        self.mode = self.mode(cx);
        self.opening = false;
        self.field = None;
        if self.document.take().is_none() {
            return;
        }
        self.fetched = Some(std::mem::take(&mut self.sent));
        let (project, id) = (self.project.clone(), self.id.clone());
        Host::call(
            cx,
            self.machine,
            articles::Request::close {
                project,
                article: id,
            },
        )
        .detach();
    }

    /// How wide this page is actually drawn, against the app's own default.
    /// One answer, so the pane and the menu that toggles it cannot disagree.
    pub fn wide(&self, default: bool) -> bool {
        self.full_width.unwrap_or(default)
    }

    /// How this page's margin shows its comments, against the app's own
    /// default.
    pub fn comments_shown(&self, default: CommentDisplay) -> CommentDisplay {
        self.comment_display.unwrap_or(default)
    }

    /// Which form the document is in. The document's answer where there is
    /// one: an editor switches it, and an undo can step back over a switch.
    pub fn mode(&self, cx: &App) -> Mode {
        match &self.document {
            Some(document) => document.read(cx).mode(),
            None => self.mode,
        }
    }

    /// The sidebar's label.
    pub fn label(&self) -> &str {
        match self.title.is_empty() {
            true => UNNAMED,
            false => &self.title,
        }
    }

    /// Put a field over the title, and fetch the markdown to make the
    /// document under it once it lands. Idempotent — reopening an article is
    /// what keeps its undo history.
    pub fn open(&mut self, cx: &mut Context<Workspace>) {
        if self.document.is_some() || self.opening {
            return;
        }
        if self.field.is_none() {
            // The document's own heading type, so the title is set the way the
            // page would set its own first heading.
            let h1 = cx.typography().h1;
            let title = self.title.clone();
            let field = cx.new(|cx| {
                let mut field = TextField::new(cx)
                    .with_frame(false)
                    // One line, because a title is: a pasted newline folds to a
                    // space.
                    .with_shape(Shape::Line)
                    .with_key_context(TITLE_CONTEXT)
                    .with_placeholder(UNNAMED)
                    .with_metrics(h1);
                field.set_content(title, cx);
                field
            });
            cx.observe(&field, |workspace, field, cx| {
                workspace.write_article(field.entity_id(), cx);
            })
            .detach();
            self.field = Some(field);
        }
        self.opening = true;
        let fetch = self.fetch(cx);
        Host::call(cx, self.machine, fetch).detach();
    }

    /// The call asking for the markdown, answered once the writes asked for
    /// before have landed, under a new ticket.
    fn fetch(&self, cx: &App) -> articles::Request {
        let ticket = cx.global::<Host>().ticket();
        self.ticket.set(ticket);
        self.due.set(false);
        articles::Request::fetch {
            project: self.project.clone(),
            article: self.id.clone(),
            ticket,
        }
    }

    /// Take the markdown a fetch answered: the document is made of it where
    /// the article is opening.
    pub fn fetched(
        &mut self,
        ticket: u64,
        markdown: Result<String, String>,
        cx: &mut Context<Workspace>,
    ) {
        if ticket != self.ticket.get() || self.document.is_some() {
            return;
        }
        let markdown = markdown.unwrap_or_default();
        match std::mem::take(&mut self.opening) {
            true => self.load(markdown, cx),
            false => self.fetched = Some(markdown),
        }
        self.forget_disk();
    }

    /// Put a document holding `markdown` under the title, and hold the
    /// article open in the runtime.
    fn load(&mut self, markdown: String, cx: &mut Context<Workspace>) {
        let mode = self.mode;
        let document = cx.new(|cx| Document::new(&markdown, cx).with_mode(mode));
        language::Here::ensure(fences(document.read(cx).doc()), cx);
        cx.subscribe(
            &document,
            |workspace, document, event: &DocumentEvent, cx| {
                if event.edits.is_empty() && !event.edited() {
                    return;
                }
                workspace.send_article(document.entity_id(), event, cx);
                // On every change rather than on open alone: a fence is usually
                // tagged after it is made, and the grammar is wanted the moment it
                // is named.
                language::Here::ensure(fences(document.read(cx).doc()), cx);
            },
        )
        .detach();
        let (revision, source) = {
            let document = document.read(cx);
            (document.revision(), document.source())
        };
        self.sent = source.clone();
        self.fetched = None;
        self.document = Some(document);
        let (project, article) = (self.project.clone(), self.id.clone());
        Host::call(
            cx,
            self.machine,
            articles::Request::open {
                project,
                article,
                revision,
                markdown: source,
                fetched: Some(markdown),
            },
        )
        .detach();
    }

    /// Send the runtime the edits `event` made to the document.
    pub fn send(&mut self, event: &DocumentEvent, cx: &mut App) {
        let Some(document) = &self.document else {
            return;
        };
        if event.edits.is_empty() {
            return;
        }
        let edits = event
            .edits
            .iter()
            .map(|edit| Edit {
                range: edit.range.clone(),
                text: edit.text.clone(),
            })
            .collect();
        let (project, article, revision) = (self.project.clone(), self.id.clone(), event.revision);
        let edited = Host::call(
            cx,
            self.machine,
            articles::Request::edit {
                project: project.clone(),
                article: article.clone(),
                revision,
                edits,
            },
        );
        let (held, machine) = (document.clone(), self.machine);
        edited
            .answered_in_app(cx, move |kept, cx| {
                if matches!(kept, articles::Response::edit(true)) {
                    return;
                }
                let (revision, markdown) = {
                    let document = held.read(cx);
                    (document.revision(), document.source())
                };
                let open = articles::Request::open {
                    project,
                    article,
                    revision,
                    markdown,
                    fetched: None,
                };
                Host::call(cx, machine, open).detach();
            })
            .detach();
        self.sent = document.read(cx).source();
        self.forget_disk();
        self.touched = artifact::stamp::now();
        self.stale = None;
    }

    /// Point this article at `there`, the same article as it landed in
    /// another project: its document, field and comments stay as they are.
    pub fn repoint(&mut self, there: &Article, cx: &mut App) {
        self.project = there.project.clone();
        self.path = there.path.clone();
        self.id = there.id.clone();
        self.adopt(Held::from(there), cx);
    }

    /// Make `change`, another writer's, in the document as an edit of its
    /// own.
    pub fn apply(&self, change: &Change, cx: &mut App) -> Result<(), String> {
        let document = self
            .document
            .as_ref()
            .ok_or_else(|| "the article is not open".to_owned())?;
        let (revision, source) = {
            let document = document.read(cx);
            (document.revision(), document.source())
        };
        let edits: Vec<SourceEdit> = change
            .edits(revision, &source)?
            .into_iter()
            .map(|edit| SourceEdit::new(edit.range, edit.text))
            .collect();
        document
            .update(cx, |document, cx| document.apply(revision, &edits, cx))
            .map_err(|error| error.to_string())
    }

    fn know_comments(&mut self) {
        let newest = self
            .comments
            .comments
            .iter()
            .map(|comment| comment.id)
            .max();
        self.known_comment = self.known_comment.max(newest.unwrap_or_default());
    }

    /// Take `fresh`, the comments as the runtime holds them, against the
    /// markdown it holds.
    pub fn take_comments(&mut self, fresh: Comments, cx: &mut App) {
        let answered = self.filed_by_agent(&fresh);
        self.comments = fresh;
        self.know_comments();
        if let Some(id) = answered {
            self.active_comment = Some(id);
        }
        self.place_comments(cx);
    }

    /// Hand the runtime the comments, their ranges as the document holds them.
    fn save_comments(&mut self, cx: &mut App) {
        if let Some(document) = &self.document {
            let (placed, ranges) = document.read(cx).source_with_anchors();
            for comment in &mut self.comments.comments {
                if let Some(range) = ranges
                    .iter()
                    .find(|(id, _)| id.0 == comment.id)
                    .and_then(|(_, range)| range.clone())
                {
                    comment.start = range.start;
                    comment.end = range.end;
                }
            }
            self.comments.stamp(&placed);
        }
        let (project, article, comments) =
            (self.project.clone(), self.id.clone(), self.comments.clone());
        Host::call(
            cx,
            self.machine,
            articles::Request::save_comments {
                project,
                article,
                comments,
            },
        )
        .detach();
    }

    /// The newest open comment an agent has just filed in `fresh`: a note it
    /// added, or an answer on one. What the margin opens on when it lands.
    fn filed_by_agent(&self, fresh: &Comments) -> Option<u64> {
        fresh
            .comments
            .iter()
            .filter(|comment| !comment.resolved)
            .filter(|comment| {
                match self
                    .comments
                    .comments
                    .iter()
                    .find(|held| held.id == comment.id)
                {
                    None => comment.id > self.known_comment,
                    Some(held) => comment.agent_replies() > held.agent_replies(),
                }
            })
            .map(|comment| comment.id)
            .max()
    }

    /// Hand the comments' ranges to the document, which carries them through
    /// edits from here on.
    fn place_comments(&self, cx: &mut App) {
        let Some(document) = &self.document else {
            return;
        };
        let anchors = self
            .comments
            .comments
            .iter()
            .map(|comment| SourceAnchor {
                id: AnchorId(comment.id),
                range: comment.range(),
                state: self.wash(comment),
                actionable: comment.opens(),
            })
            .collect();
        let text = self.sent.clone();
        document.update(cx, |document, cx| {
            document.set_source_anchors(&text, anchors, cx)
        });
    }

    /// Repaint the comments' washes over the ranges the document holds, and
    /// say again which of them a press opens.
    fn restate_comments(&self, cx: &mut App) {
        let Some(document) = &self.document else {
            return;
        };
        let anchors: Vec<Anchor> = document
            .read(cx)
            .anchors()
            .iter()
            .map(|anchor| {
                let held = self
                    .comments
                    .comments
                    .iter()
                    .find(|comment| comment.id == anchor.id.0);
                Anchor {
                    state: held.map_or(anchor.state, |comment| self.wash(comment)),
                    actionable: held.map_or(anchor.actionable, Comment::opens),
                    ..anchor.clone()
                }
            })
            .collect();
        if document.read(cx).anchors() != anchors.as_slice() {
            document.update(cx, |document, cx| document.set_anchors(anchors, cx));
        }
    }

    fn wash(&self, comment: &Comment) -> markdown::Annotation {
        if comment.resolved {
            markdown::Annotation::Resolved
        } else if [self.active_comment, self.hovered_comment].contains(&Some(comment.id)) {
            markdown::Annotation::Active
        } else {
            markdown::Annotation::Open
        }
    }

    /// Open one comment's note, or close the one open.
    pub fn activate_comment(&mut self, id: Option<u64>, cx: &mut App) {
        self.active_comment = id;
        self.restate_comments(cx);
    }

    pub fn hover_comment(&mut self, id: Option<u64>, cx: &mut App) {
        // A resolved comment's text is washed but has no note.
        let id = id.filter(|id| {
            self.comments
                .comments
                .iter()
                .any(|comment| comment.id == *id && comment.opens())
        });
        if self.hovered_comment != id {
            self.hovered_comment = id;
            self.restate_comments(cx);
        }
    }

    /// Mark one comment resolved, or open again.
    pub fn resolve_comment(&mut self, id: u64, resolved: bool, cx: &mut App) {
        let Some(comment) = self.comments.comments.iter_mut().find(|c| c.id == id) else {
            return;
        };
        comment.resolved = resolved;
        if resolved && self.active_comment == Some(id) {
            self.active_comment = None;
        }
        self.save_comments(cx);
        self.restate_comments(cx);
    }

    /// Add the reader's follow-up `question` to comment `id`'s thread.
    pub fn ask_on_comment(&mut self, id: u64, question: String, cx: &mut App) {
        let Some(comment) = self.comments.get_mut(id) else {
            return;
        };
        comment.reply(Author::Reader, question, None);
        self.save_comments(cx);
        self.restate_comments(cx);
    }

    pub fn delete_comment(&mut self, id: u64, cx: &mut App) {
        self.comments.comments.retain(|comment| comment.id != id);
        if self.active_comment == Some(id) {
            self.active_comment = None;
        }
        self.save_comments(cx);
        self.place_comments(cx);
    }

    /// Hand the runtime the title the field holds, where it moved. Answers
    /// whether it did, which is what the caller repaints on.
    pub fn write(&mut self, cx: &mut App) -> bool {
        let Some(field) = &self.field else {
            return false;
        };
        let title = field.read(cx).content().to_string();
        if self.title == title {
            return false;
        }
        self.title = title.clone();
        let (project, article) = (self.project.clone(), self.id.clone());
        Host::call(
            cx,
            self.machine,
            articles::Request::rename {
                project,
                article,
                title,
            },
        )
        .detach();
        true
    }

    /// Keep the document and have it written over what another writer left —
    /// the pane's other way out of the notice.
    pub fn keep(&mut self, cx: &mut App) {
        self.stale = None;
        let Some(document) = &self.document else {
            return;
        };
        let (revision, source) = {
            let document = document.read(cx);
            (document.revision(), document.source())
        };
        let (project, article) = (self.project.clone(), self.id.clone());
        Host::call(
            cx,
            self.machine,
            articles::Request::open {
                project,
                article,
                revision,
                markdown: source,
                fetched: None,
            },
        )
        .detach();
    }

    /// Take what another writer left on disk over the document — what the
    /// pane's Reload does. The undo history goes with what it was a history
    /// of.
    pub fn revert(&mut self, cx: &mut App) {
        let Some(disk) = self.stale.take() else {
            return;
        };
        if let Some(document) = &self.document {
            document.update(cx, |document, cx| document.reload(&disk, cx));
        }
    }

    /// The words in the open document as last sent: each run of letters or
    /// digits, and each CJK character on its own. `None` while it is not open.
    pub fn words(&self) -> Option<usize> {
        self.document.as_ref()?;
        Some(*self.words.get_or_init(|| {
            unicode_segmentation::UnicodeSegmentation::unicode_words(self.sent.as_str()).count()
        }))
    }

    /// Drop what is derived from the markdown: it has changed.
    fn forget_disk(&mut self) {
        self.disk = OnceCell::new();
        self.words = OnceCell::new();
        self.preview = OnceCell::new();
    }

    /// The markdown: as last sent for an open article, and as the runtime
    /// last answered for one not open, fetched again where it is due. Empty
    /// until the first fetch lands.
    fn markdown(&self, cx: &App) -> &str {
        if self.document.is_some() {
            return &self.sent;
        }
        if self.due.get() {
            Host::call_soon(cx, self.machine, self.fetch(cx));
        }
        self.fetched.as_deref().unwrap_or_default()
    }

    /// The start of its body as plain text — see [`artifact::text::preview`].
    pub fn preview(&self, cx: &App) -> &str {
        let markdown = self.markdown(cx);
        self.preview
            .get_or_init(|| artifact::text::preview(markdown))
    }

    pub fn disk(&self, cx: &App) -> Rc<Disk> {
        let source = self.markdown(cx);
        self.disk
            .get_or_init(|| {
                let text = source.to_owned();
                let blocks = markdown::parse_ranges(&text).block_ranges;
                Rc::new(Disk { text, blocks })
            })
            .clone()
    }

    /// A fresh generated cover. Adding one and shuffling are the same act —
    /// the first cover an article is given is already a throw.
    pub fn shuffled_cover(&self) -> Cover {
        let seed = cover::Seed::next(&self.path, self.cover.as_deref());
        Cover::Drawn {
            stem: seed.0,
            svg: seed.svg(),
        }
    }
}

/// What a reader gets, out of what the pane holds.
impl From<&Article> for layout::Article {
    fn from(article: &Article) -> Self {
        Self {
            id: article.id.clone(),
            title: article.title.clone(),
            archived: article.archived,
            touched: article.touched,
            created: article.created,
            cover: article.cover.as_deref().and_then(file_url::from_path),
            labels: article.labels.clone(),
        }
    }
}

/// The article as the runtime last said it is held.
impl From<&Article> for Held {
    fn from(article: &Article) -> Self {
        Self {
            number: article.number,
            id: article.id.clone(),
            properties: Properties {
                title: article.title.clone(),
                archived: article.archived,
                full_width: article.full_width,
                comments: article.comment_display,
                labels: article.labels.clone(),
            },
            touched: article.touched,
            created: article.created,
            cover: article.cover.as_deref().and_then(file_url::from_path),
        }
    }
}

/// The languages the document's fences are tagged with.
pub(crate) fn fences(doc: &markdown::Doc) -> Vec<String> {
    doc.blocks
        .iter()
        .filter_map(|block| match &block.kind {
            markdown::BlockKind::Code { language, .. } => language.clone(),
            _ => None,
        })
        .collect()
}
