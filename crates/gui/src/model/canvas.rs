//! A canvas the window shows: the runtime's record of it, and the document
//! its panes edit. Every write is a `protocol::canvases` call on the runtime.

use crate::model::host::Host;
use artifact::{
    article::Article,
    canvas::{Canvas as Record, Edit},
    error::Error,
    kind::Kind,
    project::Project as _,
    reference::Reference,
};
use bezel::gpui::{AppContext as _, Context, Entity, Subscription};
use canvas::{Change, Document, DocumentChange, DocumentEvent, model};
use protocol::{canvases::Handler as _, projects::Handler as _};
use std::path::PathBuf;

pub struct Canvas {
    /// The canvas as the runtime last answered it. While `error` is set, its
    /// version is the one the refused save was made over.
    pub record: Record,
    pub document: Entity<Document>,
    pub error: Option<String>,
    /// The directory of its project, as the runtime holds it open.
    project: PathBuf,
    _changed: Subscription,
}

impl Canvas {
    pub fn new(record: Record, project: PathBuf, cx: &mut Context<Self>) -> Self {
        let document = cx.new(|_| Document::new(record.document.clone()));
        let changed = cx.subscribe(&document, |this, _, event: &DocumentEvent, cx| {
            if matches!(event.change, DocumentChange::Edited(_)) {
                this.save(cx);
            }
        });
        Self {
            record,
            document,
            error: None,
            project,
            _changed: changed,
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let current = (**self.document.read(cx)).clone();
        if self.record.document == current && self.error.is_none() {
            return;
        }
        let (project, id) = (self.project.clone(), self.record.id.clone());
        let version = self.record.version.clone().unwrap_or_default();
        let saved = Host::run(cx, |runtime| {
            runtime.canvases().save(project, id, current, version)
        });
        match saved {
            Ok(held) => {
                self.record = held.into();
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    pub fn convert_to_article(
        &mut self,
        id: &str,
        project: &str,
        cx: &mut Context<Self>,
    ) -> Result<Article, String> {
        let mut node = self
            .document
            .read(cx)
            .node(id)
            .cloned()
            .ok_or("card no longer exists")?;
        if node.kind != model::TEXT {
            return Err("only a text card can become an article".into());
        }
        let store = cx.global::<Host>().runtime.store(&self.project);
        let article = store
            .create_article(node.text.as_deref().unwrap_or_default())
            .map_err(|error| error.to_string())?;
        let (root, article_id) = (store.root().to_path_buf(), article.id.clone());
        let number = Host::run(cx, |runtime| {
            runtime.number(root, Kind::Article, article_id)
        })
        .ok_or("the article could not be numbered")?;
        node.kind = model::LINK.into();
        node.text = None;
        node.url = Some(Reference::entry(Some(project), number, None).link());
        let edit = Edit {
            nodes: vec![node.clone()],
            ..Edit::default()
        };
        let (path, canvas) = (self.project.clone(), self.record.id.clone());
        let version = self.record.version.clone().unwrap_or_default();
        let edited = Host::run(cx, |runtime| {
            runtime.canvases().edit(path, canvas, edit, version)
        });
        match edited {
            Ok(held) => self.record = held.into(),
            Err(error) => {
                let _ = store.remove_article(&article.id);
                return Err(error);
            }
        }
        self.document.update(cx, |document, cx| {
            document.edit(vec![Change::UpdateNode { node }], cx)
        });
        self.error = None;
        cx.notify();
        Ok(article)
    }

    /// Take `record`, the canvas as the runtime holds it now. While a save is
    /// refused, its document and version wait for [`Self::reload`] or
    /// [`Self::keep`].
    pub fn adopt(&mut self, record: Record, cx: &mut Context<Self>) {
        if self.error.is_some() {
            if self.record.properties != record.properties || self.record.number != record.number {
                self.record.properties = record.properties;
                self.record.number = record.number;
                cx.notify();
            }
            return;
        }
        if self.record.version == record.version {
            return;
        }
        if self.record.document != record.document {
            self.document.update(cx, |document, cx| {
                document.reload(record.document.clone(), cx)
            });
        }
        self.record = record;
        cx.notify();
    }

    /// A save over another writer's change, which disk kept: the document
    /// stays as it is here until [`Self::reload`] or [`Self::keep`].
    pub fn refused(&mut self, cx: &mut Context<Self>) {
        self.error = Some(Error::Stale.to_string());
        cx.notify();
    }

    /// The canvas as the runtime holds it, read now.
    fn held(&self, cx: &mut Context<Self>) -> Option<Record> {
        let (project, id) = (self.project.clone(), self.record.id.clone());
        Host::run(cx, |runtime| runtime.canvases().read(project, id)).map(Record::from)
    }

    /// Drop what is here for the canvas as the runtime holds it.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(record) = self.held(cx) {
            self.document.update(cx, |document, cx| {
                document.reload(record.document.clone(), cx)
            });
            self.record = record;
            self.error = None;
            cx.notify();
        }
    }

    /// Save the document here over the canvas as the runtime holds it.
    pub fn keep(&mut self, cx: &mut Context<Self>) {
        if let Some(record) = self.held(cx) {
            self.record.version = record.version;
            self.save(cx);
        }
    }
}
