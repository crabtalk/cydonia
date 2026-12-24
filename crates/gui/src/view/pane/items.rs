//! The views a pane holds: one per board, article, table, app and session it has
//! shown, made the first time it shows each and kept so that showing one again
//! finds it where the pane left it.

use super::{Tab, find::Searchable as _};
use crate::{
    model::{
        session::SessionId,
        workspace::{Entry, Member},
    },
    view::{
        app::{AppView, page::AppPage},
        article::ArticleView,
        board::BoardView,
        canvas::CanvasView,
        component::transcript::{Drawn, SessionView},
        design::DesignView,
        table::TableView,
    },
};
use artifact::kind::Kind;
use bezel::gpui::{App, AppContext as _, Context, Entity};

impl Tab {
    /// The entry of `kind` the tab shows.
    fn shown_of(&self, kind: Kind) -> Option<Entry> {
        self.entry
            .entry()
            .filter(|entry| entry.kind == kind)
            .cloned()
    }

    /// The app the tab shows.
    fn shown_app(&self) -> Option<String> {
        match &self.entry {
            Member::App { app } => Some(app.clone()),
            Member::Entry(_) => None,
        }
    }

    /// The session the pane shows.
    pub(crate) fn shown_session(&self, cx: &App) -> Option<SessionId> {
        self.workspace.read(cx).session_id_of(Some(&self.entry), cx)
    }

    /// Make the views for what the pane is about to draw.
    pub(crate) fn sync_items(&mut self, cx: &mut Context<Self>) {
        for design in &self.designs {
            if self.entry.entry() != Some(&design.read(cx).entry) {
                design.update(cx, |design, _| design.park());
            }
        }
        if let Some(board) = self.shown_of(Kind::Board) {
            self.board_view(board, cx);
        }
        if let Some(article) = self.shown_of(Kind::Article) {
            let view = self.article_view(article, cx);
            view.update(cx, |view, cx| view.ensure_editor(cx));
        }
        if let Some(canvas) = self.shown_of(Kind::Canvas) {
            self.canvas_view(canvas, cx);
        }
        if let Some(design) = self.shown_of(Kind::Design)
            && self.design_shown(cx).is_none()
        {
            let workspace = self.workspace.read(cx);
            if let Some(source) = workspace.design_entity(&design).cloned()
                && let Some(project) = workspace.project(design.project)
            {
                let folder = project.local_root(cx).design_dir(&design.id).ok();
                let root = self.root.clone();
                let workspace = self.workspace.clone();
                let source_view =
                    cx.new(|cx| DesignView::new(design, source, folder, root, workspace, cx));
                self.designs.push(source_view);
            }
        }
        if let Some(table) = self.shown_of(Kind::Table) {
            self.table_view(table, cx);
        }
        if let Some(app) = self.shown_app() {
            match self.workspace.read(cx).served(&app).is_some() {
                true => self.app_page(app, cx),
                false => {
                    self.app_view(app, cx);
                }
            }
        }
        if let Some(session) = self.shown_session(cx) {
            self.session_view(session, cx);
        }
    }

    /// The pane's view of `board`, made the first time it shows it.
    pub(crate) fn board_view(&mut self, board: Entry, cx: &mut Context<Self>) -> Entity<BoardView> {
        if let Some(view) = self.boards.iter().find(|view| view.read(cx).board == board) {
            return view.clone();
        }
        let (workspace, root, pane) = (
            self.workspace.clone(),
            self.root.clone(),
            Some(self.entry.clone()),
        );
        let (docs, sort, find) = (
            self.card_docs.clone(),
            self.board_sort.clone(),
            self.find(cx),
        );
        let view = cx.new(|cx| BoardView::new(board, pane, workspace, root, docs, sort, cx));
        view.update(cx, |view, cx| view.set_find(find, cx));
        self.boards.push(view.clone());
        view
    }

    /// The board view the pane draws, where it shows a board.
    pub(crate) fn board_shown(&self, cx: &App) -> Option<Entity<BoardView>> {
        let board = self.shown_of(Kind::Board)?;
        self.boards
            .iter()
            .find(|view| view.read(cx).board == board)
            .cloned()
    }

    /// The pane's view of `article`, made the first time it shows it.
    pub(crate) fn article_view(
        &mut self,
        article: Entry,
        cx: &mut Context<Self>,
    ) -> Entity<ArticleView> {
        if let Some(view) = self
            .articles
            .iter()
            .find(|view| view.read(cx).article == article)
        {
            return view.clone();
        }
        let (workspace, root, find) = (self.workspace.clone(), self.root.clone(), self.find(cx));
        let view = cx.new(|cx| ArticleView::new(article, workspace, root, cx));
        view.update(cx, |view, cx| view.set_find(find, cx));
        self.articles.push(view.clone());
        view
    }

    /// The article view the pane draws, where it shows an article.
    pub(crate) fn article_shown(&self, cx: &App) -> Option<Entity<ArticleView>> {
        let article = self.shown_of(Kind::Article)?;
        self.articles
            .iter()
            .find(|view| view.read(cx).article == article)
            .cloned()
    }

    pub(crate) fn design_shown(&self, cx: &App) -> Option<Entity<DesignView>> {
        let entry = self.shown_of(Kind::Design)?;
        self.designs
            .iter()
            .find(|view| view.read(cx).entry == entry)
            .cloned()
    }

    pub(crate) fn canvas_view(
        &mut self,
        canvas: Entry,
        cx: &mut Context<Self>,
    ) -> Option<Entity<CanvasView>> {
        if let Some(view) = self
            .canvases
            .iter()
            .find(|view| view.read(cx).canvas == canvas)
        {
            return Some(view.clone());
        }
        let workspace = self.workspace.read(cx);
        let source = workspace.canvas_entity(&canvas)?.clone();
        let path = workspace
            .project(canvas.project)?
            .local_root(cx)
            .path()
            .to_path_buf();
        let (root, workspace) = (self.root.clone(), self.workspace.clone());
        let view = cx.new(|cx| CanvasView::new(canvas, source, root, workspace, path, cx));
        self.canvases.push(view.clone());
        Some(view)
    }

    pub(crate) fn canvas_shown(&self, cx: &App) -> Option<Entity<CanvasView>> {
        let entry = self.shown_of(Kind::Canvas)?;
        self.canvases
            .iter()
            .find(|view| view.read(cx).canvas == entry)
            .cloned()
    }

    /// The pane's view of `table`, made the first time it shows it.
    pub(crate) fn table_view(&mut self, table: Entry, cx: &mut Context<Self>) -> Entity<TableView> {
        if let Some(view) = self.tables.iter().find(|view| view.read(cx).table == table) {
            return view.clone();
        }
        let (workspace, root) = (self.workspace.clone(), self.root.clone());
        let source = workspace
            .read(cx)
            .table_entity(&table)
            .expect("table is open")
            .clone();
        let view = cx.new(|cx| TableView::new(table, workspace, root, source, cx));
        self.tables.push(view.clone());
        view
    }

    /// Show the sheet `sheet` of the table the pane shows, with `range` of
    /// its cells selected.
    pub(crate) fn show_sheet(
        &mut self,
        sheet: u32,
        range: Option<artifact::table::Range>,
        cx: &mut Context<Self>,
    ) {
        let Some(table) = self.shown_of(Kind::Table) else {
            return;
        };
        let view = self.table_view(table, cx);
        view.update(cx, |view, cx| {
            view.show_sheet(sheet, cx);
            if let Some(range) = range {
                view.show_range(range, cx);
            }
        });
    }

    /// The table view the pane draws, where it shows a table.
    pub(crate) fn table_shown(&self, cx: &App) -> Option<Entity<TableView>> {
        let table = self.shown_of(Kind::Table)?;
        self.tables
            .iter()
            .find(|view| view.read(cx).table == table)
            .cloned()
    }

    /// The pane's view of the app `app`, made the first time it shows it.
    pub(crate) fn app_view(&mut self, app: String, cx: &mut Context<Self>) -> Entity<AppView> {
        if let Some(view) = self.apps.iter().find(|view| view.read(cx).app == app) {
            return view.clone();
        }
        let workspace = self.workspace.clone();
        let view = cx.new(|cx| AppView::new(app, workspace, cx));
        self.apps.push(view.clone());
        view
    }

    /// Make the pane's view of the app `app` of an MCP server's, the first time
    /// it shows it.
    fn app_page(&mut self, app: String, cx: &mut Context<Self>) {
        if self.app_pages.iter().any(|page| page.read(cx).app == app) {
            return;
        }
        let Some(held) = self.workspace.read(cx).served(&app) else {
            return;
        };
        let (title, run) = (held.app.title.clone(), held.run.clone());
        let page = cx.new(|cx| AppPage::new(app, title, run, cx));
        self.app_pages.push(page);
    }

    /// The page the pane draws, where it shows an app of an MCP server's.
    pub(crate) fn page_shown(&self, cx: &App) -> Option<Entity<AppPage>> {
        let app = self.shown_app()?;
        self.app_pages
            .iter()
            .find(|page| page.read(cx).app == app)
            .cloned()
    }

    /// The app view the pane draws, where it shows an app.
    pub(crate) fn app_shown(&self, cx: &App) -> Option<Entity<AppView>> {
        let app = self.shown_app()?;
        self.apps
            .iter()
            .find(|view| view.read(cx).app == app)
            .cloned()
    }

    /// The pane's view of session `id`, made the first time it shows it.
    pub(crate) fn session_view(
        &mut self,
        id: SessionId,
        cx: &mut Context<Self>,
    ) -> Entity<SessionView> {
        if let Some(view) = self
            .sessions
            .iter()
            .find(|view| view.read(cx).session == id)
        {
            return view.clone();
        }
        let (workspace, root, pane) = (
            self.workspace.clone(),
            self.root.clone(),
            Some(self.entry.clone()),
        );
        let find = self.find(cx);
        let view = cx.new(|cx| SessionView::new(id, pane, Drawn::Pane, 0., workspace, root, cx));
        view.update(cx, |view, cx| view.set_find(find, cx));
        self.sessions.push(view.clone());
        view
    }

    /// The session view the pane draws, where it shows a session.
    pub(crate) fn session_shown(&self, cx: &App) -> Option<Entity<SessionView>> {
        let id = self.shown_session(cx)?;
        self.sessions
            .iter()
            .find(|view| view.read(cx).session == id)
            .cloned()
    }
}
