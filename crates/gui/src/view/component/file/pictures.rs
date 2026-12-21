//! The pictures in a rendered document — a markdown file's preview or an
//! article — each opened in another application from a button over it: the
//! remembered application, or a pick from the ones that open its kind.
//!
//! A picture on the web is fetched into [`Assets`] and opened from there. With
//! an editor to relink, the document is pointed at the copy; without one it
//! keeps pointing at the web. A picture on disk is watched once it is
//! handed over, and repainted when the other application saves it.
//!
//! A picture of a project on another machine is read from the mirror, which
//! tracks its document's `assets/` and each picture drawn, and has no button.

use crate::{
    model::{
        mirror::{Mirror, Tracked},
        settings::Opens,
        workspace::Workspace,
    },
    view::component::file::{
        external::{self, Application, Applications, Target},
        picture::Picture,
    },
};
use bezel::{
    gpui::{AnyElement, Context, Entity, Subscription, WeakEntity, prelude::*, px},
    theme::{ControlSize, Theme},
    ui::{popover, widgets::Buttons as _},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

/// Where a picture fetched off the web is kept.
#[derive(Clone, PartialEq)]
pub(crate) enum Assets {
    /// The project's `.cydonia/assets/`, by the project's root.
    Project(PathBuf),
    /// A directory of its own, such as an article's `assets/`.
    Dir(PathBuf),
}

pub(crate) struct Pictures {
    /// The directory a relative picture path is joined onto.
    base: PathBuf,
    assets: Assets,
    /// What went wrong opening the last picture, for the host to show.
    pub(crate) error: Option<String>,
    /// What opens a picture, by its lowercase extension. `None` while the
    /// list is being made.
    apps: HashMap<String, Entity<Applications>>,
    _apps: Vec<Subscription>,
    workspace: WeakEntity<Workspace>,
    /// The picture whose list of applications is open, by block.
    menu: popover::Popup<usize>,
    /// The document to point at a fetched copy, as one undo step.
    editor: Option<WeakEntity<editor::Editor>>,
    watching: HashMap<PathBuf, (Entity<Picture>, Subscription)>,
    /// Whether `base` is the mirror of a directory on another machine.
    remote: bool,
    /// What the mirror tracks for these pictures, by the path here.
    tracked: HashMap<PathBuf, (Entity<Tracked>, Subscription)>,
}

/// A picture's kind, off the extension of its URL's path.
fn kind(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    Some(Path::new(path).extension()?.to_str()?.to_ascii_lowercase())
}

impl Pictures {
    pub(crate) fn new(
        base: PathBuf,
        assets: Assets,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            remote: Mirror::remote(cx, &base).is_some(),
            base,
            assets,
            error: None,
            apps: HashMap::new(),
            _apps: Vec::new(),
            workspace,
            menu: popover::Popup::default(),
            editor: None,
            watching: HashMap::new(),
            tracked: HashMap::new(),
        };
        if let Assets::Dir(dir) = &this.assets {
            this.track(dir.clone(), cx);
        }
        this
    }

    /// Have the mirror track `path`, where it is the link of one on another
    /// machine.
    fn track(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.tracked.contains_key(&path) {
            return;
        }
        if let Some(tracked) = Mirror::track(cx, &path) {
            let watch = cx.observe(&tracked, |_, _, cx| cx.notify());
            self.tracked.insert(path, (tracked, watch));
        }
    }

    fn watch(&mut self, url: &str, cx: &mut Context<Self>) {
        if url.contains("://") {
            return;
        }
        let path = self.base.join(url);
        if self.watching.contains_key(&path) {
            return;
        }
        if self.remote && !matches!(&self.assets, Assets::Dir(dir) if path.starts_with(dir)) {
            self.track(path.clone(), cx);
        }
        let picture = Picture::open(path.clone(), self.workspace.clone(), cx);
        let watch = cx.observe(&picture, |_, _, cx| cx.notify());
        self.watching.insert(path, (picture, watch));
    }

    /// Point each picture fetched from here on in `editor` at its copy.
    pub(crate) fn relink_in(&mut self, editor: WeakEntity<editor::Editor>) {
        self.editor = Some(editor);
    }

    /// Point relative paths at `base` and fetches at `assets`.
    pub(crate) fn place(&mut self, base: PathBuf, assets: Assets) {
        self.base = base;
        self.assets = assets;
    }

    /// The button over each picture, for an editor's or a preview's
    /// `image_overlay`. Built once: it reads `this` each time it is drawn,
    /// and lists what opens a kind of picture the first time one is drawn.
    pub(crate) fn overlay(this: &Entity<Self>) -> markdown::ImageOverlay {
        let view = this.downgrade();
        Rc::new(move |ix, url, _, cx| {
            let pictures = view.upgrade()?;
            if !url.contains("://")
                && !pictures
                    .read(cx)
                    .watching
                    .contains_key(&pictures.read(cx).base.join(url))
            {
                pictures.update(cx, |this, cx| this.watch(url, cx));
            }
            if pictures.read(cx).remote {
                return None;
            }
            let kind = kind(url)?;
            if !pictures.read(cx).apps.contains_key(&kind) {
                pictures.update(cx, |this, cx| this.list(kind.clone(), cx));
            }
            let listed = pictures.read(cx).apps.get(&kind)?.clone();
            listed.update(cx, |listed, cx| listed.refresh(cx));
            let apps = listed.read(cx).apps.clone()?;
            pictures.update(cx, |this, cx| this.button(ix, url, apps, cx))
        })
    }

    fn list(&mut self, kind: String, cx: &mut Context<Self>) {
        let apps = Applications::get(&kind, true, cx);
        self._apps.push(cx.observe(&apps, |_, _, cx| cx.notify()));
        self.apps.insert(kind, apps);
    }

    /// Open the picture at `url` in `target`, fetching it first when it is on
    /// the web.
    fn open_picture(&mut self, url: &str, target: Target, cx: &mut Context<Self>) {
        let url = url.to_owned();
        let base = self.base.clone();
        let assets = self.assets.clone();
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn({
                    let url = url.clone();
                    async move {
                        let file = match url.contains("://") {
                            true => fetch(&url, &assets)?,
                            false => base.join(&url),
                        };
                        external::open(&file, &target)?;
                        anyhow::Ok(file)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match opened {
                    Ok(file) if url.contains("://") => this.relink(&url, &file, cx),
                    Ok(_) => {}
                    Err(error) => this.error = Some(format!("Open with failed: {error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Pictures {
    /// Point the editor's pictures at `url` to `file`, relative to the base.
    fn relink(&mut self, url: &str, file: &Path, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        let local = file.strip_prefix(&self.base).unwrap_or(file);
        let local = local.to_string_lossy().into_owned();
        editor.update(cx, |editor, cx| editor.relink(url, &local, cx));
    }
}

/// Fetch the picture at `url` into `assets`, named for its bytes.
fn fetch(url: &str, assets: &Assets) -> anyhow::Result<PathBuf> {
    use anyhow::Context as _;
    use artifact::project::fs::Project;

    let dir = match assets {
        Assets::Project(root) => {
            let project = Project::new(root);
            project.init()?;
            project.assets()
        }
        Assets::Dir(dir) => dir.clone(),
    };
    let bytes = crate::model::media::download(url)?;
    let format = image::guess_format(&bytes)?;
    let extension = format.extensions_str().first().copied().unwrap_or("png");
    crate::model::media::store(&dir, &bytes, extension).context("Could not save the picture")
}

/// The picture button's menu.
fn menu(pictures: &mut Pictures) -> &mut popover::Popup<usize> {
    &mut pictures.menu
}

impl Pictures {
    /// `[icon] App ▾`: the press opens the picture in the app, the chevron
    /// lists the others and the folder.
    fn button(
        &mut self,
        ix: usize,
        url: &str,
        apps: Rc<Vec<Application>>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = Theme::of(cx).clone();
        let opener = external::opener(Opens::Pictures);
        let app = external::current(&apps, &opener)?.clone();
        let url: Rc<str> = url.into();
        let mut split = theme.split_button(
            ("picture-open", ix),
            ("picture-apps", ix),
            app.icon(px(16.), theme.text_muted),
            app.name().to_owned(),
            ControlSize::Regular,
        );
        split.main = split.main.on_click(cx.listener({
            let (url, target) = (url.clone(), app.target());
            move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_picture(&url, target.clone(), cx);
            }
        }));
        if external::alone(&apps, &opener) {
            return Some(split.build_alone().into_any_element());
        }
        split.more = popover::menu_trigger_matching(
            split.more,
            menu,
            move |open| *open == ix,
            move |_| ix,
            cx,
        );
        let list = (self.menu.as_open() == Some(&ix)).then(|| {
            let mut card =
                popover::dismiss_on_out(popover::popover_card(&theme).min_w(px(200.)), menu, cx);
            let view = cx.entity().downgrade();
            if external::LISTS {
                for (row, pick) in apps.iter().enumerate() {
                    if opener.hides(pick.path()) {
                        continue;
                    }
                    let (view, url, chosen) = (view.clone(), url.clone(), pick.clone());
                    card = card.child(external::app_row(
                        &theme,
                        ("picture-app", row),
                        pick,
                        move |_, cx| {
                            external::choose(Opens::Pictures, Some(chosen.path().to_owned()));
                            let _ = view.update(cx, |this, cx| {
                                popover::close_popup(this, cx, menu);
                                this.open_picture(&url, chosen.target(), cx)
                            });
                        },
                    ));
                }
            } else {
                card = card.child(
                    external::reveal_row(&theme, ("picture-reveal", ix)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            popover::close_popup(this, cx, menu);
                            this.open_picture(&url, Target::Folder, cx);
                        },
                    )),
                );
            }
            popover::anchored_menu_below_end("picture-apps-menu", card.into_any_element(), None)
        });
        Some(split.build(list).into_any_element())
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/pictures.rs"]
mod tests;
