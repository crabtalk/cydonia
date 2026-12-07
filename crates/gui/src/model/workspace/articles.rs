//! The articles a project holds, and the two surfaces each one opens. Every
//! write is a `protocol::articles` call on the runtime; the articles change on
//! the events it makes.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::host::Host;
use artifact::{article::properties::CommentDisplay, kind::Kind};
use editor::DocumentEvent;
use protocol::{
    article::{Change, Cover, Event},
    articles, editors,
};

impl Workspace {
    /// A fresh document in the active project, opened as it lands — an empty
    /// article has nothing to look at but the caret.
    pub fn new_article(&mut self, cx: &mut Context<Self>) -> Task<Option<usize>> {
        self.create_article(cx).answered(self, cx, |this, ix, cx| {
            let ix = ix?;
            this.open_article(this.active?, ix, cx);
            Some(ix)
        })
    }

    /// A fresh document in the active project, not opened — what a space's
    /// pane takes as a tab without leaving the space.
    pub fn create_article(&mut self, cx: &mut Context<Self>) -> Task<Option<usize>> {
        let Some(project) = self.active.and_then(|ix| self.projects.get(ix)) else {
            return Task::ready(None);
        };
        let (id, machine, create) = (
            project.id,
            project.machine,
            articles::Request::create {
                project: project.path.clone(),
                title: String::new(),
                markdown: String::new(),
            },
        );
        self.call(machine, create, cx)
            .answered(self, cx, move |this, made, _| {
                let articles::Response::create(Ok(made)) = made else {
                    return None;
                };
                this.project(id)?.article_ix(&made.id)
            })
    }

    /// Serve the runtime's `editors` from this window: an agent's change to an
    /// article open here is made in its document.
    pub(super) fn serve_editors(&self, cx: &mut Context<Self>) {
        let mut asks = Host::serve::<editors::Service>(cx);
        cx.spawn(async move |workspace, cx| {
            while let Some((machine, request, reply)) = asks.next().await {
                let answer = workspace.update(cx, |workspace, cx| match request {
                    editors::Request::edit {
                        project,
                        article,
                        change,
                    } => editors::Response::edit(
                        workspace.edit_article(machine, &project, &article, &change, cx),
                    ),
                    editors::Request::Snapshot => editors::Response::Snapshot(()),
                });
                let Ok(answer) = answer else {
                    return;
                };
                let _ = reply.send(Ok(answer));
            }
        })
        .detach();
    }

    /// Make `change` in the document of article `id` of `machine`'s project
    /// at `project`, where it is open.
    fn edit_article(
        &mut self,
        machine: Machine,
        project: &Path,
        id: &str,
        change: &Change,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let project = self.ids.intern(machine, project);
        let article = self
            .project_ix(project)
            .and_then(|ix| {
                let open = &self.projects[ix];
                open.articles.get(open.article_ix(id)?)
            })
            .ok_or_else(|| "the article is not open in this window".to_owned())?;
        article.apply(change, cx)
    }

    /// Apply an `articles` event to the project it is about.
    pub(super) fn apply_article(&mut self, machine: Machine, event: Event, cx: &mut Context<Self>) {
        let id = self.ids.intern(machine, event.project());
        let Some(ix) = self.project_ix(id) else {
            return;
        };
        if let Event::Moved {
            article,
            to,
            landed,
            ..
        } = event
        {
            self.moved_article(ix, article, &to, landed, cx);
            return;
        }
        let open = &mut self.projects[ix];
        match event {
            Event::Listed(shelf) => {
                let selected = open
                    .article
                    .and_then(|ix| open.articles.get(ix))
                    .map(|article| article.id.clone());
                let mut held: HashMap<String, Article> = open
                    .articles
                    .drain(..)
                    .map(|article| (article.id.clone(), article))
                    .collect();
                open.articles = shelf
                    .articles
                    .into_iter()
                    .map(|fresh| match held.remove(&fresh.id) {
                        Some(mut kept) => {
                            kept.adopt(fresh, cx);
                            kept
                        }
                        None => Article::new(machine, &shelf.project, fresh),
                    })
                    .collect();
                // One whose move has not been answered stays until it is.
                open.articles
                    .extend(held.into_values().filter(|article| article.moving));
                open.article = selected.and_then(|id| open.article_ix(&id));
            }
            Event::Changed { project, article } => match open.article_ix(&article.id) {
                Some(at) => open.articles[at].adopt(article, cx),
                None => {
                    open.articles
                        .insert(0, Article::new(machine, &project, article));
                    open.article = open.article.map(|at| at + 1);
                }
            },
            Event::Read { article, .. } => {
                if let Some(at) = open.article_ix(&article.id) {
                    open.articles[at].adopt(article, cx);
                }
            }
            Event::Removed { article, .. } => {
                let Some(at) = open.article_ix(&article) else {
                    return;
                };
                open.articles.remove(at);
                open.article = open
                    .article
                    .filter(|open| *open != at)
                    .map(|open| if open > at { open - 1 } else { open });
            }
            Event::Edited {
                article,
                change,
                markdown,
                ..
            } => {
                let Some(at) = open.article_ix(&article) else {
                    return;
                };
                if open.articles[at].apply(&change, cx).is_err() {
                    open.articles[at].stale = Some(markdown);
                }
            }
            Event::Diverged {
                article, markdown, ..
            } => {
                let Some(at) = open.article_ix(&article) else {
                    return;
                };
                open.articles[at].stale = Some(markdown);
            }
            Event::Commented {
                article, comments, ..
            } => {
                let Some(at) = open.article_ix(&article) else {
                    return;
                };
                open.articles[at].take_comments(comments, cx);
            }
            Event::Fetched {
                article,
                ticket,
                markdown,
                ..
            } => {
                let Some(at) = open.article_ix(&article) else {
                    return;
                };
                open.articles[at].fetched(ticket, markdown, cx);
            }
            Event::Moved { .. } | Event::Covered { .. } => {}
        }
        cx.notify();
    }

    /// Take the runtime's answer to a move of article `id` out of project
    /// `from`: where it landed, the article leaves `from`'s list for its place
    /// in the project at `to`, keeping its document, and its tab and panes
    /// point there.
    fn moved_article(
        &mut self,
        from: usize,
        id: String,
        to: &Path,
        landed: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.projects[from].article_ix(&id) else {
            return;
        };
        self.projects[from].articles[at].moving = false;
        let Ok(landed) = landed else {
            return;
        };
        let source = &mut self.projects[from];
        let mut article = source.articles.remove(at);
        source.article = source
            .article
            .filter(|open| *open != at)
            .map(|open| if open > at { open - 1 } else { open });
        // Its sessions went with it, and are held where it landed.
        self.drop_article_sessions(from, &id, cx);
        let target = self.ids.intern(self.projects[from].machine, to);
        if let Some(there) = self.project_ix(target)
            && let Some(ix) = self.projects[there].article_ix(&landed)
        {
            let arrived = &mut self.projects[there].articles[ix];
            article.repoint(arrived, cx);
            *arrived = article;
        }
        let from = self.projects[from].id;
        self.repoint_tab(
            &Member::new(from, Kind::Article, id),
            Member::new(target, Kind::Article, landed),
            cx,
        );
        cx.notify();
    }

    /// The directory of the project the article at `path` is in, and its id.
    fn article_key(&self, path: &Path) -> Option<(Machine, PathBuf, String)> {
        let (ix, article) = self.article_at(path)?;
        let open = &self.projects[ix];
        Some((open.machine, open.path.clone(), article.id.clone()))
    }

    pub fn archive_article(&mut self, path: &Path, archived: bool, cx: &mut Context<Self>) {
        let Some((machine, project, id)) = self.article_key(path) else {
            return;
        };
        let archive = articles::Request::archive {
            project,
            article: id,
            archived,
        };
        self.call(machine, archive, cx).detach();
        self.prune_archived(cx);
        cx.notify();
    }

    /// The article a file names, and the project it is open in.
    pub fn article_at(&self, path: &Path) -> Option<(usize, &Article)> {
        self.projects.iter().enumerate().find_map(|(ix, open)| {
            let article = open.articles.iter().find(|article| article.path == path)?;
            Some((ix, article))
        })
    }

    /// The article a file names, wherever it is open — what the sidebar
    /// addresses one by, since an index moves when a neighbour is made.
    pub fn article_at_mut(&mut self, path: &Path) -> Option<&mut Article> {
        self.projects
            .iter_mut()
            .flat_map(|open| open.articles.iter_mut())
            .find(|article| article.path == path)
    }

    /// Every project's articles are on show, so picking one brings its project
    /// forward with it.
    pub fn open_article(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some(article) = self
            .projects
            .get_mut(project)
            .and_then(|open| open.articles.get_mut(ix))
        else {
            return;
        };
        article.open(cx);
        self.projects[project].article = Some(ix);
        let id = self.projects[project].articles[ix].id.clone();
        self.active = Some(project);
        self.remember(project, Kind::Article, id, cx);
        self.take_events(cx);
        cx.notify();
    }

    /// Give an article its editor without picking it, for a drawer that shows
    /// it over another entry's pane.
    pub fn load_article(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        if let Some(article) = self
            .projects
            .get_mut(project)
            .and_then(|open| open.articles.get_mut(ix))
        {
            article.open(cx);
            self.take_events(cx);
        }
    }

    /// Move an article, its folder, assets and sessions with it, into another
    /// open project, once its edits are written. It stays where it is until
    /// the runtime's [`Event::Moved`] lands.
    pub fn move_article(&mut self, from: usize, ix: usize, to: usize, cx: &mut Context<Self>) {
        if from == to
            || self.projects.get(from).map(|open| open.machine)
                != self.projects.get(to).map(|open| open.machine)
        {
            return;
        }
        let (Some(source), Some(target)) = (
            self.projects.get(from).map(|open| open.path.clone()),
            self.projects.get(to).map(|open| open.path.clone()),
        ) else {
            return;
        };
        let Some(article) = self
            .projects
            .get_mut(from)
            .and_then(|open| open.articles.get_mut(ix))
        else {
            return;
        };
        article.write(cx);
        article.moving = true;
        let id = article.id.clone();
        let project = self.projects[from].id;
        let move_to = articles::Request::move_to {
            project: source,
            article: id.clone(),
            to: target,
        };
        let machine = self.projects[from].machine;
        self.call(machine, move_to, cx)
            .answered(self, cx, move |this, asked, _| {
                if !matches!(asked, articles::Response::move_to(true))
                    && let Some(article) = this
                        .projects
                        .iter_mut()
                        .find(|open| open.id == project)
                        .and_then(|open| open.article_ix(&id).map(|ix| &mut open.articles[ix]))
                {
                    article.moving = false;
                }
            })
            .detach();
    }

    /// Let go of the sessions opened under article `id` in the project at
    /// `project`.
    fn drop_article_sessions(&mut self, project: usize, id: &str, cx: &App) {
        if let Some(open) = self.projects.get_mut(project) {
            open.sessions
                .retain(|held| held.chat.read(cx).article.as_deref() != Some(id));
        }
    }

    /// Drop the article: its files go with it.
    pub fn delete_article(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some((machine, path, id)) = self.projects.get(project).and_then(|open| {
            Some((
                open.machine,
                open.path.clone(),
                open.articles.get(ix)?.id.clone(),
            ))
        }) else {
            return;
        };
        self.drop_article_sessions(project, &id, cx);
        self.call(
            machine,
            articles::Request::remove {
                project: path,
                article: id,
            },
            cx,
        )
        .detach();
    }

    /// Take what another writer left over the document — what the pane's
    /// notice offers. See [`Article::revert`].
    pub fn revert_article(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(article) = self.article_at_mut(path) else {
            return;
        };
        article.revert(cx);
        cx.notify();
    }

    /// Keep the document instead, and have it written over what landed — the
    /// other half of the same notice. See [`Article::keep`].
    pub fn keep_article(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(article) = self.article_at_mut(path) else {
            return;
        };
        article.keep(cx);
        cx.notify();
    }

    pub fn active_article(&self) -> Option<&Article> {
        let project = self.active_project()?;
        project.articles.get(project.article?)
    }

    /// Put the picture at `source` over one article, or take its cover off for
    /// `None`.
    pub fn set_cover(&mut self, on: &Path, source: Option<&Path>, cx: &mut Context<Self>) {
        let cover = source.map(|source| Cover::Picture(source.to_path_buf()));
        self.cover(on, cover, cx);
    }

    /// Cut one article a new cover — see [`Article::shuffled_cover`].
    pub fn shuffle_cover(&mut self, on: &Path, cx: &mut Context<Self>) {
        let Some((_, article)) = self.article_at(on) else {
            return;
        };
        let cover = article.shuffled_cover();
        self.cover(on, Some(cover), cx);
    }

    /// Put `cover` over the article at `on`, or take its cover off for `None`.
    fn cover(&mut self, on: &Path, cover: Option<Cover>, cx: &mut Context<Self>) {
        let Some((machine, project, id)) = self.article_key(on) else {
            return;
        };
        let set = articles::Request::set_cover {
            project,
            article: id,
            cover,
        };
        self.call(machine, set, cx).detach();
    }

    /// Set one page across the pane, or back in the column; `None` hands it
    /// back to the reader's default.
    pub fn set_full_width(&mut self, on: &Path, wide: Option<bool>, cx: &mut Context<Self>) {
        if let Some((machine, project, id)) = self.article_key(on) {
            let set = articles::Request::set_full_width {
                project,
                article: id,
                wide,
            };
            self.call(machine, set, cx).detach();
        }
    }

    /// Set how one page's margin shows its comments; `None` hands it back to
    /// the reader's default.
    pub fn set_comment_display(
        &mut self,
        on: &Path,
        display: Option<CommentDisplay>,
        cx: &mut Context<Self>,
    ) {
        if let Some((machine, project, id)) = self.article_key(on) {
            let set = articles::Request::set_comment_display {
                project,
                article: id,
                display,
            };
            self.call(machine, set, cx).detach();
        }
    }

    /// Open one comment's note in an article's margin, or close the one open.
    pub fn activate_comment(&mut self, on: &Path, id: Option<u64>, cx: &mut Context<Self>) {
        if let Some(article) = self.article_at_mut(on) {
            article.activate_comment(id, cx);
            cx.notify();
        }
    }

    /// The pointer came over one comment's note, or left them all.
    pub fn hover_comment(&mut self, on: &Path, id: Option<u64>, cx: &mut Context<Self>) {
        if let Some(article) = self.article_at_mut(on) {
            article.hover_comment(id, cx);
            cx.notify();
        }
    }

    /// Resolve one comment, or open it again.
    pub fn resolve_comment(&mut self, on: &Path, id: u64, resolved: bool, cx: &mut Context<Self>) {
        if let Some(article) = self.article_at_mut(on) {
            article.resolve_comment(id, resolved, cx);
            self.take_events(cx);
            cx.notify();
        }
    }

    /// Ask a follow-up on one comment — see [`Article::ask_on_comment`].
    pub fn ask_on_comment(&mut self, on: &Path, id: u64, question: String, cx: &mut Context<Self>) {
        if let Some(article) = self.article_at_mut(on) {
            article.ask_on_comment(id, question, cx);
            self.take_events(cx);
            cx.notify();
        }
    }

    pub fn delete_comment(&mut self, on: &Path, id: u64, cx: &mut Context<Self>) {
        if let Some(article) = self.article_at_mut(on) {
            article.delete_comment(id, cx);
            self.take_events(cx);
            cx.notify();
        }
    }

    /// The title changed. Found by the field's entity.
    pub fn write_article(&mut self, changed: EntityId, cx: &mut Context<Self>) {
        let found = self.projects.iter_mut().find_map(|project| {
            project.articles.iter_mut().find(|article| {
                article
                    .field
                    .as_ref()
                    .is_some_and(|field| field.entity_id() == changed)
            })
        });
        let Some(article) = found else {
            return;
        };
        let id = article.id.clone();
        let written = article.write(cx);
        if written {
            self.take_events(cx);
        }
        if self.keep_edited(Kind::Article, &id) || written {
            cx.notify();
        }
    }

    /// The document changed: send the runtime its edits. Found by the
    /// document's entity.
    pub fn send_article(
        &mut self,
        changed: EntityId,
        event: &DocumentEvent,
        cx: &mut Context<Self>,
    ) {
        let found = self.projects.iter_mut().find_map(|project| {
            project.articles.iter_mut().find(|article| {
                article
                    .document
                    .as_ref()
                    .is_some_and(|document| document.entity_id() == changed)
            })
        });
        let Some(article) = found else {
            return;
        };
        let id = article.id.clone();
        article.send(event, cx);
        self.keep_edited(Kind::Article, &id);
        cx.notify();
    }
}
