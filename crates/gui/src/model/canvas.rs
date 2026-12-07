//! A canvas the window shows: the runtime's record of it, and the document
//! its panes edit. Every write is a `protocol::canvases` call on the runtime.

use crate::model::{
    host::{Answered as _, Host},
    project::Machine,
};
use artifact::{
    canvas::{Canvas as Record, Edit},
    error::Error,
    reference::Reference,
};
use bezel::gpui::{AppContext as _, Context, Entity, Subscription, Task};
use canvas::{Change, Document, DocumentChange, DocumentEvent, model};
use protocol::{article::Held, articles, canvases};
use std::path::PathBuf;

pub struct Canvas {
    /// The canvas as the runtime last answered it. While `error` is set, its
    /// version is the one the refused save was made over.
    pub record: Record,
    pub document: Entity<Document>,
    pub error: Option<String>,
    /// The machine of its project.
    machine: Machine,
    /// The directory of its project, as the runtime holds it open.
    project: PathBuf,
    _changed: Subscription,
}

impl Canvas {
    pub fn new(record: Record, machine: Machine, project: PathBuf, cx: &mut Context<Self>) -> Self {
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
            machine,
            project,
            _changed: changed,
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let current = (**self.document.read(cx)).clone();
        if self.record.document == current && self.error.is_none() {
            return;
        }
        let save = canvases::Request::save {
            project: self.project.clone(),
            canvas: self.record.id.clone(),
            document: current,
            version: self.record.version.clone().unwrap_or_default(),
        };
        Host::call(cx, self.machine, save)
            .answered(self, cx, |this, saved, cx| {
                match saved {
                    canvases::Response::save(Ok(held)) => {
                        this.record = held.into();
                        this.error = None;
                    }
                    canvases::Response::save(Err(error)) => this.error = Some(error),
                    _ => return,
                }
                cx.notify();
            })
            .detach();
    }

    /// Make text card `id` an article of `project`, the card a link to it.
    /// Answers the article.
    pub fn convert_to_article(
        &mut self,
        id: &str,
        project: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<Held, String>> {
        let Some(mut node) = self.document.read(cx).node(id).cloned() else {
            return Task::ready(Err("card no longer exists".into()));
        };
        if node.kind != model::TEXT {
            return Task::ready(Err("only a text card can become an article".into()));
        }
        let create = articles::Request::create {
            project: self.project.clone(),
            title: String::new(),
            markdown: node.text.clone().unwrap_or_default(),
        };
        let project = project.to_owned();
        let created = Host::call(cx, self.machine, create);
        cx.spawn(async move |this, cx| {
            let closed = |_| "the canvas has closed".to_owned();
            let article = match created.await {
                articles::Response::create(article) => article?,
                _ => return Err("the article was not made".to_owned()),
            };
            let number = article.number.ok_or("the article could not be numbered")?;
            node.kind = model::LINK.into();
            node.text = None;
            node.url = Some(Reference::entry(Some(&project), number, None).link());
            let edited = this
                .update(cx, |this, cx| {
                    let edit = canvases::Request::edit {
                        project: this.project.clone(),
                        canvas: this.record.id.clone(),
                        edit: Edit {
                            nodes: vec![node.clone()],
                            ..Edit::default()
                        },
                        version: this.record.version.clone().unwrap_or_default(),
                    };
                    Host::call(cx, this.machine, edit)
                })
                .map_err(closed)?
                .await;
            this.update(cx, |this, cx| match edited {
                canvases::Response::edit(Ok(held)) => {
                    this.record = held.into();
                    this.document.update(cx, |document, cx| {
                        document.edit(vec![Change::UpdateNode { node }], cx)
                    });
                    this.error = None;
                    cx.notify();
                    Ok(article)
                }
                edited => {
                    let remove = articles::Request::remove {
                        project: this.project.clone(),
                        article: article.id.clone(),
                    };
                    Host::call(cx, this.machine, remove).detach();
                    Err(match edited {
                        canvases::Response::edit(Err(error)) => error,
                        _ => "the canvas was not edited".to_owned(),
                    })
                }
            })
            .map_err(closed)?
        })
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

    /// The canvas as the runtime holds it, read.
    fn held(&self, cx: &mut Context<Self>) -> Task<canvases::Response> {
        let read = canvases::Request::read {
            project: self.project.clone(),
            canvas: self.record.id.clone(),
        };
        Host::call(cx, self.machine, read)
    }

    /// Drop what is here for the canvas as the runtime holds it.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.held(cx)
            .answered(self, cx, |this, held, cx| {
                let canvases::Response::read(Some(held)) = held else {
                    return;
                };
                let record = Record::from(held);
                this.document.update(cx, |document, cx| {
                    document.reload(record.document.clone(), cx)
                });
                this.record = record;
                this.error = None;
                cx.notify();
            })
            .detach();
    }

    /// Save the document here over the canvas as the runtime holds it.
    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.held(cx)
            .answered(self, cx, |this, held, cx| {
                let canvases::Response::read(Some(held)) = held else {
                    return;
                };
                this.record.version = Record::from(held).version;
                this.save(cx);
            })
            .detach();
    }
}
