//! Small text-file buffers with explicit saves and external-change detection.

use crate::model::{
    disk::{self, Files},
    file::File,
    host::Host,
    language::{Grammars as _, Installable as _},
    project::Machine,
    typography,
    workspace::Workspace,
};
use bezel::{
    gpui::{
        self, Context, Entity, Focusable, Render, Subscription, Task, WeakEntity, Window, div,
        prelude::*, px,
    },
    theme::{ControlSize, Sizing as _, TextStyle, Theme, Typeset},
    ui::{
        input::{Edit, FieldEvent, Granularity, Shape, TextField, drag_selection},
        widgets::{ButtonStyle, Buttons as _, Controls as _},
    },
};
use futures::channel::oneshot;
use markdown::AppExt as _;
use protocol::{file, files};
use std::{
    cell::Cell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

pub(crate) mod external;
mod picture;
pub(crate) mod pictures;
/// How long a keystroke waits before the file is parsed again. Every edit
/// re-parses the whole file — the field holds text, not a syntax tree — so a
/// run of typing coalesces into one parse instead of one per character.
const RECOLOUR: Duration = Duration::from_millis(40);
gpui::actions!(
    file_editor,
    [Save, IncreaseTextSize, DecreaseTextSize, ResetTextSize]
);

pub(crate) fn write_text(
    files: &dyn Files,
    path: &Path,
    saved: &str,
    source: &str,
    overwrite: bool,
) -> anyhow::Result<()> {
    if !overwrite {
        anyhow::ensure!(files.read_text(path)? == saved, file::CHANGED);
    }
    Ok(files.replace(
        path,
        source.as_bytes(),
        Box::new(|| match overwrite {
            true => Ok(()),
            false => match files.read_text(path) {
                Ok(text) if text == saved => Ok(()),
                Ok(_) => Err(std::io::Error::other(file::CHANGED)),
                Err(err) => Err(std::io::Error::other(format!("{err:#}"))),
            },
        }),
    )?)
}

fn normalized(source: &str) -> String {
    source.replace("\r\n", "\n").replace('\r', "\n")
}

fn line_endings(source: &str, saved: &str) -> String {
    if saved.contains("\r\n") && !saved.replace("\r\n", "").contains('\n') {
        source.replace('\n', "\r\n")
    } else if saved.contains('\r') && !saved.contains('\n') {
        source.replace('\n', "\r")
    } else {
        source.to_string()
    }
}

pub struct FileView {
    pub root: PathBuf,
    focus: gpui::FocusHandle,
    /// The machine the file is on, and its path there.
    pub machine: Machine,
    pub path: PathBuf,
    pub field: Entity<TextField>,
    saved: String,
    ready: bool,
    loading: bool,
    pub error: Option<String>,
    opening_external: bool,
    external_menu: external::Menu,
    pictures: Entity<pictures::Pictures>,
    /// The button over the preview's pictures, built once.
    picture_overlay: markdown::ImageOverlay,
    external_error: Option<String>,
    changed: bool,
    preview: bool,
    preview_selection: Option<markdown::Selection>,
    preview_layouts: markdown::BlockLayouts,
    /// The unit the press in the preview selected by and the span it took,
    /// while the button is down.
    preview_pressed: Option<(Granularity, Range<markdown::Cursor>)>,
    scroll: gpui::ScrollHandle,
    reveal: Rc<Cell<bool>>,
    target_line: Rc<Cell<Option<usize>>>,
    /// Updated when a missing grammar finishes installing.
    pub(super) language: Option<crate::model::language::Language>,
    grammar_status: Option<crate::model::language::Status>,
    grammar_dismissed: bool,
    _grammar_poll: Task<()>,
    _watch: Subscription,
    source: Entity<File>,
    _source_watch: Subscription,
    /// The parse in flight. Replaced by the next edit, which drops it — that
    /// is the debounce.
    _recolour: Task<()>,
}

impl FileView {
    /// Whether a markdown file shows its preview rather than its source.
    fn previewing(&self) -> bool {
        self.preview
            && matches!(
                self.language,
                Some(crate::model::language::Language::Markdown)
            )
    }

    pub fn new(
        machine: Machine,
        path: PathBuf,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| {
            TextField::new(cx)
                .with_frame(false)
                .with_shape(Shape::Grow {
                    min: 1,
                    max: usize::MAX,
                })
                .with_undo_limit(64)
                .with_key_context("FileEditor")
        });
        let watch = cx.subscribe(&field, |this, _, event: &FieldEvent, cx| {
            if matches!(event, FieldEvent::Changed(_) | FieldEvent::Moved) {
                this.reveal.set(true);
            }
            // Loading a file emits this too — `set_content` is an edit as far
            // as the field is concerned — so first paint is coloured by the
            // same path that keeps typing coloured.
            if matches!(event, FieldEvent::Changed(_)) {
                this.preview_selection = None;
                this.preview_pressed = None;
                this.recolour(cx);
            }
            cx.notify();
        });
        let source = File::open(machine, path.clone(), workspace.clone(), cx);
        let source_watch = cx.observe(&source, |this, source, cx| {
            let result = source.read(cx).result.clone();
            if let Some(result) = result {
                this.receive(result.map_err(anyhow::Error::msg), cx);
            }
        });
        let grammar_poll = cx.spawn(async move |this, cx| {
            loop {
                if !matches!(
                    this.update(cx, |this, cx| {
                        this.refresh_grammar(cx);
                        this.unpainted()
                            .and_then(crate::model::language::Spec::named)
                            .is_some()
                    }),
                    Ok(true)
                ) {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
            }
        });
        let root = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        let pictures = cx.new(|cx| {
            pictures::Pictures::new(
                root.clone(),
                pictures::Assets::Project(root.clone()),
                workspace,
                cx,
            )
        });
        cx.observe(&pictures, |this: &mut Self, pictures, cx| {
            if let Some(error) = pictures.update(cx, |pictures, _| pictures.error.take()) {
                this.external_error = Some(error);
            }
            cx.notify();
        })
        .detach();
        let picture_overlay = pictures::Pictures::overlay(&pictures);
        let mut this = Self {
            root,
            focus: cx.focus_handle(),
            language: crate::model::language::Here::of(&path),
            machine,
            path,
            field,
            saved: String::new(),
            ready: false,
            loading: true,
            error: None,
            opening_external: false,
            external_menu: external::Menu::default(),
            pictures,
            picture_overlay,
            external_error: None,
            changed: false,
            preview: true,
            preview_selection: None,
            preview_layouts: markdown::BlockLayouts::default(),
            preview_pressed: None,
            scroll: gpui::ScrollHandle::new(),
            reveal: Rc::new(Cell::new(false)),
            target_line: Rc::new(Cell::new(None)),
            grammar_status: None,
            grammar_dismissed: false,
            _grammar_poll: grammar_poll,
            _watch: watch,
            source,
            _source_watch: source_watch,
            _recolour: Task::ready(()),
        };
        let result = this.source.read(cx).result.clone();
        if let Some(result) = result {
            this.receive(result.map_err(anyhow::Error::msg), cx);
        }
        this
    }

    /// Parse the file again and hand the spans to the field.
    ///
    /// Off the main thread: the largest file this view will open is tens of
    /// milliseconds of tree-sitter, and this runs from a keystroke. The field keeps painting the spans it
    /// already has until these arrive, so the text never flashes plain
    /// mid-edit.
    fn recolour(&mut self, cx: &mut Context<Self>) {
        use crate::model::language::Language;
        // A language nothing here can paint is not worth a parse, and a file
        // whose name names nothing at all is not worth asking about.
        if !matches!(self.language, Some(Language::Ready(_) | Language::Markdown)) {
            return;
        }
        let path = self.path.clone();
        let source = self.field.read(cx).content().clone();
        self._recolour = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RECOLOUR).await;
            let parsed = source.clone();
            let spans =
                cx.background_executor()
                    .spawn(async move {
                        crate::model::language::spans(&path, &parsed).unwrap_or_default()
                    })
                    .await;
            let _ = this.update(cx, |this, cx| {
                // Edits made while this parse ran moved the text on from
                // `source`, so the spans are carried over them.
                let edit = Edit::between(&source, this.field.read(cx).content());
                let spans = spans
                    .into_iter()
                    .filter_map(|(range, kind)| Some((edit.map(range)?, kind)))
                    .collect();
                this.field
                    .update(cx, |field, cx| field.set_spans(spans, cx));
            });
        });
    }

    pub(super) fn receive(&mut self, result: anyhow::Result<String>, cx: &mut Context<Self>) {
        self.loading = false;
        match result {
            Ok(source) => {
                if !self.ready || !self.dirty(cx) {
                    if !self.ready || self.saved != source {
                        self.field
                            .update(cx, |field, cx| field.set_content(source.clone(), cx));
                        self.saved = source;
                    }
                    self.changed = false;
                    self.error = None;
                } else {
                    self.changed = source != self.saved;
                }
                self.ready = true;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn draft_snapshot(&self, cx: &gpui::App) -> Option<(String, String)> {
        self.dirty(cx).then(|| {
            (
                self.saved.clone(),
                self.field.read(cx).content().to_string(),
            )
        })
    }

    pub(super) fn restore_draft(
        &mut self,
        (saved, draft): (String, String),
        cx: &mut Context<Self>,
    ) {
        self.saved = saved;
        self.ready = true;
        self.loading = false;
        self.field
            .update(cx, |field, cx| field.set_content(draft, cx));
        cx.notify();
    }

    pub fn dirty(&self, cx: &gpui::App) -> bool {
        self.ready && self.field.read(cx).content().as_ref() != normalized(&self.saved)
    }

    /// Write the field's text to the file, over what was read only where
    /// the file still holds it unless `overwrite`. Answers whether it was
    /// written; the field keeps its text either way.
    pub fn save(&mut self, overwrite: bool, cx: &mut Context<Self>) -> Task<bool> {
        if !self.ready {
            return Task::ready(false);
        }
        let source = if self.dirty(cx) {
            line_endings(self.field.read(cx).content(), &self.saved)
        } else {
            self.saved.clone()
        };
        if source.len() as u64 > disk::TEXT_LIMIT {
            let refused = Err("Files larger than 256 KiB must be edited externally".into());
            return Task::ready(self.saved_as(refused, source, cx));
        }
        match self.machine {
            Machine::Local => {
                let written = write_text(
                    &*<dyn Files>::global(cx),
                    &self.path,
                    &self.saved,
                    &source,
                    overwrite,
                )
                .map_err(|error| error.to_string());
                Task::ready(self.saved_as(written, source, cx))
            }
            Machine::Saved(_) => {
                let (path, bytes) = (self.path.clone(), source.clone().into_bytes());
                let over = (!overwrite)
                    .then(|| artifact::project::version_of(self.saved.as_bytes()).ok())
                    .flatten();
                let answer: oneshot::Receiver<file::Event> =
                    Host::ask(cx, self.machine, move |ticket| files::Request::write {
                        path,
                        bytes,
                        over,
                        ticket,
                    });
                cx.spawn(async move |this, cx| {
                    let written = match answer.await {
                        Ok(file::Event::Written { result, .. }) => result,
                        _ => Err("The machine did not answer; the file was not saved.".into()),
                    };
                    this.update(cx, |this, cx| this.saved_as(written, source, cx))
                        .unwrap_or(false)
                })
            }
        }
    }

    /// Take `source` as the file's text where it was written.
    fn saved_as(
        &mut self,
        written: Result<(), String>,
        source: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let saved = written.is_ok();
        match written {
            Ok(()) => {
                self.source
                    .update(cx, |file, cx| file.publish(Ok(source.clone()), cx));
                self.saved = source;
                self.changed = false;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
        saved
    }

    /// The language name where this build names the file and cannot paint it.
    /// `None` covers both a painted file and one whose name names nothing.
    fn unpainted(&self) -> Option<&'static str> {
        match self.language {
            Some(crate::model::language::Language::Missing(name)) => Some(name),
            _ => None,
        }
    }

    fn refresh_grammar(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.unpainted() else {
            return;
        };
        let status = crate::model::language::Spec::named(name)
            .map_or(crate::model::language::Status::Missing, |spec| {
                spec.status()
            });
        let language = crate::model::language::Here::of(&self.path);
        if self.language != language {
            self.language = language;
            self.grammar_status = None;
            self.recolour(cx);
            cx.notify();
        } else if self.grammar_status.as_ref() != Some(&status) {
            self.grammar_status = Some(status);
            cx.notify();
        }
    }

    fn grammar_notice(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use crate::model::language::{self, Status};
        let name = self.unpainted()?;
        if !self.ready || self.grammar_dismissed || language::Spec::named(name).is_none() {
            return None;
        }
        let status = self.grammar_status.clone().unwrap_or(Status::Missing);
        let message = match &status {
            Status::Missing => format!("Install {} highlighting?", name.to_uppercase()),
            Status::Downloading { received, total } => format!(
                "Installing {name} highlighting… {} / {} KiB",
                received / 1024,
                total.div_ceil(1024)
            ),
            Status::Checking => format!("Checking {name} highlighting…"),
            Status::Failed(error) => format!("Could not install {name} highlighting: {error}"),
            Status::Ready => return None,
        };
        let active = status.active();
        let fraction = match &status {
            Status::Downloading { received, total } => *received as f32 / (*total).max(1) as f32,
            Status::Checking => 1.,
            _ => 0.,
        };
        let actions = div()
            .debug_selector(|| "grammar-actions".into())
            .ml_auto()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                theme
                    .button(
                        if active { "Hide" } else { "Not now" },
                        ButtonStyle::Ghost,
                        None,
                    )
                    .control_size(ControlSize::Small)
                    .id("dismiss-grammar")
                    .debug_selector(|| "dismiss-grammar".into())
                    .flex_none()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.grammar_dismissed = true;
                        cx.notify();
                    })),
            )
            .when(!active, |row| {
                row.child(
                    theme
                        .button(
                            if matches!(status, Status::Failed(_)) {
                                "Retry"
                            } else {
                                "Install"
                            },
                            ButtonStyle::Prominent,
                            None,
                        )
                        .control_size(ControlSize::Small)
                        .id("install-grammar")
                        .debug_selector(|| "install-grammar".into())
                        .flex_none()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(spec) = language::Spec::named(name) {
                                spec.start_install();
                            }
                            this.refresh_grammar(cx);
                        })),
                )
            });
        Some(
            div()
                .debug_selector(|| "grammar-notice".into())
                .w_full()
                .min_w_0()
                .flex_none()
                .border_t_1()
                .border_color(theme.border)
                .px(px(8.))
                .py(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .debug_selector(|| "grammar-message".into())
                                .min_w_0()
                                .max_w_full()
                                .flex_grow(1.)
                                .flex_shrink(1.)
                                .whitespace_normal()
                                .child(message),
                        )
                        .child(actions),
                )
                .when(active, |column| {
                    column.child(
                        theme
                            .progress_bar(fraction)
                            .debug_selector(|| "grammar-progress".into()),
                    )
                })
                .into_any_element(),
        )
    }

    pub fn status_bar(
        &mut self,
        files: Option<bool>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = Theme::of(cx).clone();
        let relative = self.path.strip_prefix(&self.root).unwrap_or(&self.path);
        let root_name = self
            .root
            .file_name()
            .unwrap_or(self.root.as_os_str())
            .to_string_lossy();
        let breadcrumb = format!(
            "{}  ›  {}",
            root_name,
            relative.display().to_string().replace('/', "  ›  ")
        );
        let markdown = matches!(
            self.language,
            Some(crate::model::language::Language::Markdown)
        );
        let bar = super::status::bar(&theme)
            .child(super::status::path(&self.path, breadcrumb))
            .when(markdown && self.ready, |row| {
                row.child(
                    div()
                        .id("file-mode")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.preview = !this.preview;
                            this.preview_pressed = None;
                            if this.preview {
                                window.focus(&this.focus, cx);
                            } else {
                                window.focus(&this.field.focus_handle(cx), cx);
                            }
                            cx.notify();
                        }))
                        .child(if self.preview {
                            "View source"
                        } else {
                            "Preview"
                        }),
                )
            })
            .when_some(self.unpainted(), |row, name| {
                row.child(
                    div()
                        .id("file-language")
                        .debug_selector(|| "file-language".into())
                        .flex_none()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.grammar_dismissed = !this.grammar_dismissed;
                            cx.notify();
                        }))
                        .child(name),
                )
            })
            .children(files.map(|open| super::status::files_toggle(open, &theme)))
            .when(self.dirty(cx), |row| {
                row.child(
                    div()
                        .id("file-save")
                        .cursor_pointer()
                        .child("Save •")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save(false, cx).detach();
                        })),
                )
            });
        // A machine's files are not handed to this computer's apps.
        let bar = bar.when(self.machine == Machine::Local, |bar| {
            bar.child(self.external_button(cx))
        });
        bar.into_any_element()
    }

    fn open_external(&mut self, target: external::Target, cx: &mut Context<Self>) {
        let opens_file = matches!(
            target,
            external::Target::Application(_) | external::Target::Default
        );
        if self.opening_external {
            return;
        }
        let saved = match opens_file && self.dirty(cx) {
            true => self.save(false, cx),
            false => Task::ready(true),
        };
        self.opening_external = true;
        self.external_error = None;
        let path = self.path.clone();
        cx.spawn(async move |this, cx| {
            if !saved.await {
                let _ = this.update(cx, |this, cx| {
                    this.opening_external = false;
                    cx.notify();
                });
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { external::open(&path, &target) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.opening_external = false;
                this.external_error = result
                    .err()
                    .map(|error| format!("Open with failed: {error:#}"));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Read the file again, over the field's edits.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let read = File::read(self.machine, self.path.clone(), cx);
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(source) => {
                        this.field
                            .update(cx, |field, cx| field.set_content(source.clone(), cx));
                        this.source
                            .update(cx, |file, cx| file.publish(Ok(source.clone()), cx));
                        this.saved = source;
                        this.ready = true;
                        this.changed = false;
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}

impl FileView {
    pub(super) fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        self.preview = false;
        self.target_line.set(Some(line.max(1)));
        cx.notify();
    }

    fn source_view(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        let starts = line_starts(self.field.read(cx).content());
        let size = typography::file_size(cx);
        let gutter = px(starts.len().to_string().len() as f32 * size * 0.65 + 20.);
        let field = self.field.clone();
        let scroll = self.scroll.clone();
        let reveal = self.reveal.clone();
        let target_line = self.target_line.clone();
        let ready = self.ready;
        let font = gpui::font(theme.font_mono.clone());
        let color = theme.text_faint;
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .id("file-source")
                    .size_full()
                    .map(|el| bezel::ui::scroll::scrolls(el, bezel::ui::scroll::Axes::Vertical))
                    .track_scroll(&self.scroll)
                    .pl(gutter + px(8.))
                    .pr(px(8.))
                    .py(px(8.))
                    .font_family(theme.font_mono.clone())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.field.focus_handle(cx), cx);
                        }),
                    )
                    .child(self.field.clone()),
            )
            .child(
                gpui::canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, window, cx| {
                        let field = field.read(cx);
                        if ready
                            && let Some(line) = target_line.get()
                            && let Some(at) = starts
                                .get(line.saturating_sub(1).min(starts.len().saturating_sub(1)))
                            && let Some(row) = field.offset_bounds(*at)
                        {
                            let offset = scroll.offset();
                            let y = (offset.y + scroll.bounds().top() - row.top())
                                .clamp(-scroll.max_offset().y, px(0.));
                            scroll.set_offset(gpui::point(offset.x, y));
                            target_line.set(None);
                            reveal.set(false);
                            window.request_animation_frame();
                        }
                        if reveal.replace(false)
                            && field.focus_handle(cx).is_focused(window)
                            && let Some(caret) = field.offset_bounds(field.cursor())
                        {
                            let viewport = scroll.bounds();
                            let offset = scroll.offset();
                            let mut y = offset.y;
                            if caret.top() < viewport.top() {
                                y += viewport.top() - caret.top();
                            } else if caret.bottom() > viewport.bottom() {
                                y -= caret.bottom() - viewport.bottom();
                            }
                            y = y.clamp(-scroll.max_offset().y, px(0.));
                            if y != offset.y {
                                scroll.set_offset(gpui::point(offset.x, y));
                                window.request_animation_frame();
                            }
                        }
                        let first = starts.partition_point(|at| {
                            field
                                .offset_bounds(*at)
                                .is_some_and(|row| row.bottom() < bounds.top())
                        });
                        let rows: Vec<_> = starts
                            .iter()
                            .enumerate()
                            .skip(first)
                            .filter_map(|(index, at)| {
                                field.offset_bounds(*at).map(|row| (index, row))
                            })
                            .take_while(|(_, row)| row.top() < bounds.bottom())
                            .filter(|(_, row)| row.top() >= bounds.top())
                            .collect();
                        for (index, row) in rows {
                            let number = (index + 1).to_string();
                            let run = gpui::TextRun {
                                len: number.len(),
                                font: font.clone(),
                                color,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let line = window.text_system().shape_line(
                                number.into(),
                                px(size),
                                &[run],
                                None,
                            );
                            let origin =
                                gpui::point(bounds.right() - line.width - px(6.), row.top());
                            let _ = line.paint(
                                origin,
                                row.size.height,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    },
                )
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(gutter),
            )
            .child(bezel::ui::scroll::Overlay::new(
                "file-source-scrollbar",
                &self.scroll,
                gpui::Axis::Vertical,
            ))
            .into_any_element()
    }
}

impl Focusable for FileView {
    /// The field while the source shows; the view's own handle over a
    /// preview, which has no caret.
    fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        match self.previewing() {
            true => self.focus.clone(),
            false => self.field.focus_handle(cx),
        }
    }
}

impl Render for FileView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let size = typography::file_size(cx);
        self.field.update(cx, |field, cx| {
            field.set_metrics(
                bezel::theme::Metrics::from(TextStyle::Body)
                    .scaled(size / TextStyle::Body.painted()),
                cx,
            );
        });
        let preview_doc = (self.previewing() && self.ready).then(|| {
            Rc::new(markdown::parse_with(
                self.field.read(cx).content(),
                &cx.marks(),
            ))
        });
        if preview_doc.is_some() {
            // The root is set after the view is made, and the base is the
            // file's folder.
            let base = self
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let assets = pictures::Assets::Project(self.root.clone());
            self.pictures
                .update(cx, |pictures, _| pictures.place(base, assets));
        }
        let overlay = preview_doc.is_some().then(|| self.picture_overlay.clone());
        let doc = preview_doc.unwrap_or_default();
        let base = self.path.parent().map(Path::to_path_buf);
        let notice = self.error.clone().or_else(|| self.changed.then(|| "File changed on disk. Reload discards your edits; overwrite saves your version.".into()));
        let external_notice = self.external_error.clone().map(|error| {
            div()
                .p(px(8.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(error)
                .child(
                    div()
                        .id("dismiss-open-with-error")
                        .cursor_pointer()
                        .child("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.external_error = None;
                            cx.notify();
                        })),
                )
                .into_any_element()
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context("FileEditor")
            .track_focus(&self.focus)
            .on_action(|_: &IncreaseTextSize, _, cx| typography::zoom_file(1., cx))
            .on_action(|_: &DecreaseTextSize, _, cx| typography::zoom_file(-1., cx))
            .on_action(|_: &ResetTextSize, _, cx| typography::reset_file_zoom(cx))
            .when(self.previewing(), |panel| {
                panel
                    .on_action(cx.listener(|this, _: &bezel::ui::input::Copy, _, cx| {
                        let Some(selection) = this.preview_selection else {
                            return;
                        };
                        let doc = markdown::parse_with(this.field.read(cx).content(), &cx.marks());
                        let text = markdown::render::selectable::copied(&doc, selection);
                        if !text.is_empty() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        }
                    }))
                    .on_action(cx.listener(|this, _: &bezel::ui::input::SelectAll, _, cx| {
                        let doc = markdown::parse_with(this.field.read(cx).content(), &cx.marks());
                        this.preview_selection = Some(markdown::Selection::all(&doc));
                        cx.notify();
                    }))
            })
            .on_action(cx.listener(|this, _: &Save, _, cx| {
                this.save(false, cx).detach();
            }))
            .children(external_notice)
            .when_some(notice, |panel, notice| {
                panel.child(
                    div()
                        .p(px(8.))
                        .text_style(TextStyle::Caption)
                        .text_color(theme.text_muted)
                        .child(notice)
                        .child(
                            div()
                                .flex()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .id("file-reload")
                                        .cursor_pointer()
                                        .child("Reload")
                                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                                )
                                .when(self.ready, |row| {
                                    row.child(
                                        div()
                                            .id("file-overwrite")
                                            .cursor_pointer()
                                            .child("Overwrite")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save(true, cx).detach();
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .when(self.loading, |panel| {
                panel.child(div().p(px(16.)).child("Loading file…"))
            })
            .when(self.ready, |panel| {
                if self.previewing() {
                    panel.child(
                        div()
                            .id("file-preview")
                            .cursor(gpui::CursorStyle::IBeam)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener({
                                    let doc = doc.clone();
                                    move |this, event: &gpui::MouseDownEvent, window, cx| {
                                        window.focus(&this.focus, cx);
                                        let unit = Granularity::of_clicks(event.click_count);
                                        let span = this
                                            .preview_layouts
                                            .hit(event.position)
                                            .map(|(cursor, _)| cursor.span(unit, &doc));
                                        this.preview_selection = span.clone().map(|span| {
                                            markdown::Selection::new(span.start, span.end)
                                        });
                                        this.preview_pressed = span.map(|span| (unit, span));
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_mouse_move(cx.listener({
                                let doc = doc.clone();
                                move |this, event: &gpui::MouseMoveEvent, _, cx| {
                                    if let Some((unit, pressed)) = this.preview_pressed.clone()
                                        && let Some((cursor, _)) =
                                            this.preview_layouts.hit(event.position)
                                    {
                                        let (anchor, head) =
                                            drag_selection(pressed, cursor.span(unit, &doc));
                                        this.preview_selection =
                                            Some(markdown::Selection::new(anchor, head));
                                        cx.notify();
                                    }
                                }
                            }))
                            .on_mouse_up(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| this.preview_pressed = None),
                            )
                            .on_mouse_up_out(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| this.preview_pressed = None),
                            )
                            .flex_1()
                            .min_h_0()
                            .map(|el| {
                                bezel::ui::scroll::scrolls(el, bezel::ui::scroll::Axes::Vertical)
                            })
                            .p(px(16.))
                            .child(markdown::render::render_with(
                                &doc,
                                markdown::render::Editing {
                                    base: base.as_deref(),
                                    image_overlay: overlay,
                                    selection: self.preview_selection,
                                    layouts: Some(&self.preview_layouts),
                                    caret_on: false,
                                    typography: Some(
                                        cx.typography()
                                            .scaled(size / bezel::theme::base_text_size()),
                                    ),
                                    ..Default::default()
                                },
                                window,
                                cx,
                            )),
                    )
                } else {
                    panel.child(self.source_view(&theme, cx))
                }
            })
            .children(self.grammar_notice(&theme, cx))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/file.rs"]
mod tests;
