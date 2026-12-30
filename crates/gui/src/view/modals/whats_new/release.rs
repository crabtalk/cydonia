//! The latest release's notes. Rewritten, [`VERSION`] included, for a release
//! that has something to show; a release that leaves this file alone raises
//! nothing on launch.

use bezel::{
    gpui::{Context, Div, Hsla, Task, Window, div, prelude::*, px, relative},
    theme::{TextStyle, Theme, Typeset},
    ui::icons,
};
use std::time::Duration;

/// The release these notes are for.
pub(crate) const VERSION: &str = "0.2.23";

/// The pages, in order. Linux builds have no films and no apps.
pub(super) const PAGES: &[Page] = match cfg!(target_os = "linux") {
    true => &[Page::Sessions],
    false => &[Page::Film, Page::Change, Page::Apps],
};

/// What the film's picture is asked for, and the agent asked.
const ASK: &str = "Make a 10-second film of our launch in #12";
const AGENT: &str = "@claude";

/// The film's shots: each one's title, how long it plays in seconds, and the
/// caption over it.
const SHOTS: [(&str, f32, &str); 3] = [
    ("Intro", 3., "Meet Tracker"),
    ("Demo", 4., "Every issue in one place"),
    ("Try it", 3., "Try it today"),
];

/// Which of [`SHOTS`] is made again, what it is asked for, and the file
/// dropped in for it.
const PICKED: usize = 1;
const CHANGE: &str = "Show the real app here";
const FILE: &str = "demo.mp4";

/// The steps of a shot made again: the file dropped in, the shot picked, the
/// agent working on it, the two side by side, and the new one kept.
const PICK: usize = 1;
const WORK: usize = 2;
const COMPARE: usize = 3;
const KEEP: usize = 4;

/// What each finder's picture types, a step at a time, and what it finds: each
/// row's name and what it is. The first is the one opened.
const COMMAND: [&str; 3] = ["o", "open", "open iss"];
const COMMANDS: [(&str, &str); 3] = [
    ("Open Issues", "Apps \u{203a} Tracker"),
    ("Open Roadmap", "Apps \u{203a} Tracker"),
    ("Open Releases", "Apps \u{203a} Tracker"),
];
const MENTION: [&str; 3] = ["@", "@claude", "@claude#"];
const SESSIONS: [(&str, &str); 3] = [
    ("@claude#3", "Fix the login redirect"),
    ("@claude#2", "Search on mobile"),
    ("@claude#1", "Set up the project"),
];

/// How long a step holds before the next.
const STEP: Duration = Duration::from_millis(1400);

/// How tall each page's picture stands.
const PICTURE_HEIGHT: f32 = 168.;

/// A page of the notes.
#[derive(Clone, Copy)]
pub(super) enum Page {
    /// An agent makes a film.
    Film,
    /// A shot is made again, from a file of the user's.
    Change,
    /// An app opened from Search.
    Apps,
    /// An agent's session named after `@`.
    Sessions,
}

impl Page {
    /// Its line under the title.
    pub(super) fn headline(self) -> &'static str {
        match self {
            Self::Film => {
                "Ask an agent for a short film. It makes the shots, you play them here, and you export the film as an MP4 with captions and sound."
            }
            Self::Change => {
                "Drop in your own files, or pick a shot and say what to change. The new one plays beside the old, and you keep one."
            }
            Self::Apps => {
                "Apps have left the sidebar. Open one from Search, or let an agent open it in a session."
            }
            Self::Sessions => {
                "Type an agent's session after @, and pick it from the sessions of every open project."
            }
        }
    }

    /// How many steps its picture takes before it starts again.
    fn steps(self) -> usize {
        match self {
            // The shots, one a step, then each of them played.
            Self::Film => 2 * SHOTS.len() + 1,
            Self::Change => KEEP + 2,
            Self::Apps => COMMAND.len() + 2,
            Self::Sessions => MENTION.len() + 2,
        }
    }

    fn picture(self, step: usize, theme: &Theme) -> Div {
        match self {
            Self::Film => film(step, theme),
            Self::Change => change(step, theme),
            Self::Apps => finder(&COMMAND, &COMMANDS, icons::glyph::Blocks, step, theme),
            Self::Sessions => finder(&MENTION, &SESSIONS, icons::glyph::Bot, step, theme),
        }
    }
}

/// What follows the headline: the page's picture, stepped through in turn.
pub(super) struct Body {
    /// Which of [`PAGES`] is shown.
    page: usize,
    /// How many steps the page's picture has taken.
    at: usize,
    _loop: Task<()>,
}

impl Body {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            page: 0,
            at: 0,
            _loop: Self::steps(cx),
        }
    }

    pub(super) fn page(&self) -> usize {
        self.page
    }

    /// Show page `page`, its picture from the first step.
    pub(super) fn show(&mut self, page: usize, cx: &mut Context<Self>) {
        (self.page, self.at) = (page, 0);
        self._loop = Self::steps(cx);
        cx.notify();
    }

    fn steps(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STEP).await;
                let stepped = this.update(cx, |this, cx| {
                    this.at = this.at.wrapping_add(1);
                    cx.notify();
                });
                if stepped.is_err() {
                    return;
                }
            }
        })
    }
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let page = PAGES[self.page];
        div()
            .py_2()
            .child(page.picture(self.at % page.steps(), &theme))
    }
}

/// The frame every picture is drawn in.
fn picture(theme: &Theme) -> Div {
    div()
        .relative()
        .w(relative(1.))
        .h(px(PICTURE_HEIGHT))
        .overflow_hidden()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.content_bg())
        .flex()
}

/// What an agent is told.
fn message(words: &'static str, theme: &Theme) -> Div {
    div()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(8.))
        .bg(theme.element_hover)
        .text_style(TextStyle::Caption)
        .text_color(theme.text)
        .child(words)
}

/// The left of a film's picture: what the agent is asked, `held` over it, and
/// whether it is working.
fn asked(words: Div, held: Option<Div>, working: bool, theme: &Theme) -> Div {
    div()
        .w(px(150.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .justify_between()
        .p(px(8.))
        .border_r_1()
        .border_color(theme.border)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(held)
                .child(words),
        )
        .child(row(
            icons::glyph::Bot,
            AGENT,
            working.then_some("Working"),
            false,
            theme,
        ))
}

/// A film made at `step`: a shot more a step, then each of them played, with a
/// line over the tracks where the film is.
fn film(step: usize, theme: &Theme) -> Div {
    let made = step.min(SHOTS.len());
    let playing = step.checked_sub(SHOTS.len() + 1);
    let length: f32 = SHOTS.iter().map(|(_, seconds, _)| seconds).sum();
    let share = |seconds: f32| relative(seconds / length);
    let clips = SHOTS.iter().enumerate().map(|(ix, (title, seconds, _))| {
        div()
            .w(share(*seconds))
            .h_full()
            .pr(px(2.))
            // Keeps its room until it is made, so the others hold still.
            .when(ix >= made, |clip| clip.invisible())
            .child(clip(theme).child(format!("{} {title}", ix + 1)))
    });
    let music = clip(theme).child("launch.mp3");
    let done = made == SHOTS.len();
    let line = playing.map(|ix| {
        let before: f32 = SHOTS[..ix].iter().map(|(_, seconds, _)| seconds).sum();
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(share(before + SHOTS[ix].1 / 2.))
            .w(px(1.))
            .bg(theme.danger)
    });
    let tracks = div()
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(div().h(px(16.)).flex().children(clips))
        .child(
            div()
                .h(px(16.))
                .pr(px(2.))
                .when(!done, |track| track.invisible())
                .child(music),
        )
        .children(line);
    let shown = playing.or(made.checked_sub(1));
    picture(theme)
        .child(asked(message(ASK, theme), None, !done, theme))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .p(px(10.))
                .flex()
                .flex_col()
                .items_center()
                .justify_between()
                .child(screen(
                    shown.map(|ix| (ix, false)),
                    playing.is_some(),
                    176.,
                    theme,
                ))
                .child(tracks),
        )
}

/// A shot made again at `step`: from the file dropped in, to the two side by
/// side with the new one kept.
fn change(step: usize, theme: &Theme) -> Div {
    let file = row(
        icons::multimedia::Clapperboard,
        FILE,
        None,
        step == 0,
        theme,
    );
    let words = message(CHANGE, theme).when(step < PICK, |words| words.invisible());
    let asked = asked(words, Some(file), step == WORK, theme);
    let within = match step >= COMPARE {
        false => div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                screen(Some((PICKED, false)), true, 210., theme)
                    .when(step >= PICK, |screen| screen.border_color(theme.accent)),
            )
            .child(caption(
                match step {
                    WORK => "Being made again",
                    _ => "Shot 2",
                },
                theme,
            )),
        true => div()
            .flex()
            .gap(px(10.))
            .children([("Before", false), ("New", true)].map(|(name, new)| {
                let kept = new && step >= KEEP;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(caption(name, theme))
                    .child(
                        screen(Some((PICKED, new)), false, 132., theme)
                            .when(kept, |screen| screen.border_color(theme.accent)),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .text_style(TextStyle::Caption)
                            .text_center()
                            .map(|button| match new {
                                true => button.bg(theme.accent).text_color(theme.on_accent),
                                false => button.bg(theme.element_hover).text_color(theme.text),
                            })
                            .child(match new {
                                true => "Keep the new shot",
                                false => "Go back to this",
                            }),
                    )
            })),
    };
    picture(theme).child(asked).child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .child(within),
    )
}

/// A film's picture `width` wide: the shot in this place of [`SHOTS`], with
/// `true` the user's recording in it, and with `captioned` its caption.
fn screen(shot: Option<(usize, bool)>, captioned: bool, width: f32, theme: &Theme) -> Div {
    let bar = |width: f32| {
        div()
            .w(relative(width))
            .h(px(4.))
            .rounded_full()
            .bg(theme.text_faint.opacity(0.5))
    };
    let within = shot.map(|(ix, recorded)| match (ix, recorded) {
        (PICKED, false) => div()
            .w(relative(0.6))
            .flex()
            .flex_col()
            .gap(px(6.))
            .children([bar(0.9), bar(0.6), bar(0.75)]),
        (PICKED, true) => div()
            .w(relative(0.7))
            .h(relative(0.56))
            .rounded(px(4.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface_card)
            .flex()
            .overflow_hidden()
            .child(div().w(relative(0.3)).h_full().bg(theme.element_hover))
            .child(
                div()
                    .flex_1()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(bar(0.8).bg(theme.accent))
                    .children([bar(0.6), bar(0.7)]),
            ),
        (2, _) => div()
            .w(relative(0.4))
            .h(px(18.))
            .rounded_full()
            .bg(theme.accent),
        _ => div().child(
            icons::icon(icons::glyph::Blocks)
                .size(px(26.))
                .text_color(theme.accent),
        ),
    });
    let said = shot.filter(|_| captioned).map(|(ix, _)| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(5.))
            .text_center()
            .text_style(TextStyle::Caption)
            .text_color(theme.text)
            .child(SHOTS[ix].2)
    });
    div()
        .relative()
        .w(px(width))
        .h(px(width * 9. / 16.))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_raised)
        .children(within)
        .children(said)
}

/// A clip on a film's track.
fn clip(theme: &Theme) -> Div {
    div()
        .size_full()
        .px(px(5.))
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
        .text_style(TextStyle::Caption)
        .text_color(theme.text_muted)
}

fn caption(words: &'static str, theme: &Theme) -> Div {
    div()
        .text_style(TextStyle::Caption)
        .text_color(theme.text_muted)
        .child(words)
}

/// A list searched at `step`: `typed` a step at a time over the rows it finds,
/// then the first of them picked.
fn finder(
    typed: &[&'static str],
    found: &[(&'static str, &'static str)],
    glyph: &'static [u8],
    step: usize,
    theme: &Theme,
) -> Div {
    let picked = step >= typed.len();
    let typed = typed[step.min(typed.len() - 1)];
    let rows = found.iter().enumerate().map(|(ix, (name, about))| {
        // Keeps its room when it is not found, so the list holds still.
        row(glyph, name, Some(about), ix == 0 && picked, theme)
            .when(!name.to_lowercase().contains(typed), |row| row.invisible())
    });
    picture(theme).items_center().justify_center().child(
        div()
            .w(px(280.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface_card)
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(theme.border)
                    .text_style(TextStyle::Callout)
                    .text_color(theme.text)
                    .child(typed),
            )
            .child(div().p(px(6.)).flex().flex_col().gap(px(2.)).children(rows)),
    )
}

/// One row of a menu: its mark, its name and what it is, lit where `lit`.
fn row(
    glyph: &'static [u8],
    name: &'static str,
    about: Option<&'static str>,
    lit: bool,
    theme: &Theme,
) -> Div {
    let ink: Hsla = match lit {
        true => theme.text,
        false => theme.text_muted,
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(6.))
        .py(px(3.))
        .rounded(px(5.))
        .when(lit, |row| row.bg(theme.element_hover))
        .text_style(TextStyle::Caption)
        .child(icons::icon(glyph).size(px(12.)).text_color(ink))
        .child(div().flex_1().truncate().text_color(ink).child(name))
        .children(about.map(|about| div().text_color(theme.text_muted).child(about)))
}
