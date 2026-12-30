//! Writes what the website's Cydonia style kit takes from the app between the
//! marks in `cydonia.css`: the theme's colours, sizes and motion as CSS
//! variables, and the icons and the working orb as data URLs.
//!
//! ```sh
//! cargo run -p cydonia-gui --example www_kit
//! ```

use bezel::{
    agent::orbs::{
        OrbSize, OrbState,
        engine::{Frame, draw_mode_into},
        resolve_preset,
    },
    gpui::{App, Hsla, Rgba},
    motion,
    theme::{Appearance, Glass, SurfaceStyle, TextStyle, Theme, over},
    ui::icons,
};
use cydonia_gui::{boot, model::settings::Settings};
use std::fmt::Write as _;

const SHEET: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../www/src/lib/cydonia.css");
const START: &str = "/* theme: written by `cargo run -p cydonia-gui --example www_kit` */\n";
const END: &str = "/* theme: end */";
/// The orb's iris opens and closes once in this many seconds, while it turns
/// by [`ORB_TURN`] radians a second. The strip holds one opening without the
/// turn, which the stylesheet adds.
const ORB_SECONDS: f32 = std::f32::consts::TAU / 0.9;
const ORB_TURN: f32 = 0.11;
const ORB_FRAMES: usize = 84;

fn main() {
    bezel::gpui_platform::application().run(|cx| {
        boot::init(&Settings::default(), cx);
        let css = std::fs::read_to_string(SHEET).expect("cydonia.css");
        let (before, rest) = css.split_once(START).expect("the theme's first mark");
        let (_, after) = rest.split_once(END).expect("the theme's last mark");
        let (theme, icons) = (theme(cx), icons());
        std::fs::write(SHEET, format!("{before}{START}{theme}{icons}{END}{after}"))
            .expect("cydonia.css");
        cx.quit();
    });
}

/// The variables: what both appearances share, then each one's colours.
fn theme(cx: &mut App) -> String {
    let mut css = String::from(".cy {\n");
    for (name, role) in [
        ("title", TextStyle::Title),
        ("title2", TextStyle::Title2),
        ("title3", TextStyle::Title3),
        ("body", TextStyle::Body),
        ("callout", TextStyle::Callout),
        ("subheadline", TextStyle::Subheadline),
        ("caption", TextStyle::Caption),
    ] {
        line(
            &mut css,
            name,
            &format!("{}px/{}px", role.painted(), role.painted_line_height()),
        );
    }
    for (name, radius) in [
        ("control", Theme::control_radius()),
        ("button", Theme::button_radius()),
        ("panel", Theme::panel_radius()),
        ("surface", Theme::surface_radius()),
        ("bubble", Theme::bubble_radius()),
    ] {
        line(&mut css, &format!("radius-{name}"), &format!("{radius}px"));
    }
    for (name, spec) in [
        ("fade-in", motion::FADE_IN),
        ("fade", motion::FADE_QUICK),
        ("menu-in", motion::MENU_IN),
        ("menu-out", motion::MENU_OUT),
        ("dialog-in", motion::DIALOG_IN),
        ("resize", motion::RESIZE),
        ("tab-slide", motion::TAB_SLIDE),
        ("collapse", motion::COLLAPSE),
        ("hover", motion::HOVER_FADE),
    ] {
        line(&mut css, &format!("motion-{name}"), &timing(&spec));
    }
    css.push_str("}\n");
    for (selector, appearance) in [
        (".cy", Appearance::Light),
        (".cy[data-theme=\"dark\"]", Appearance::Dark),
    ] {
        Theme::install(appearance, cx);
        let theme = Theme::of(cx);
        let _ = writeln!(css, "{selector} {{");
        for (name, color) in colors(theme) {
            line(&mut css, name, &hex(color));
        }
        css.push_str("}\n");
    }
    css
}

/// One class an icon, holding its drawing for `cy-icon` to cut out, and the
/// orb's strip.
fn icons() -> String {
    let mut css = String::new();
    for (name, svg) in [
        ("arrow-left", icons::arrows::ArrowLeft),
        ("arrow-right", icons::arrows::ArrowRight),
        ("article", icons::files::FileText),
        ("board", icons::development::SquareKanban),
        ("design", icons::layout::LayoutGrid),
        ("folder", icons::files::Folder),
        ("folder-open", icons::files::FolderOpen),
        ("kanban", icons::glyph::Kanban),
        ("library", icons::text::LibraryBig),
        ("panel-left", icons::layout::PanelLeft),
        ("panel-right", icons::layout::PanelRight),
        ("plus", icons::math::Plus),
        ("search", icons::text::Search),
        ("server", icons::development::Server),
        ("session", icons::social::MessageCircle),
        ("settings", icons::account::Settings),
    ] {
        let svg = std::str::from_utf8(svg).expect("an SVG is text");
        let _ = writeln!(css, ".cy-icon-{name} {{ --cy-icon: {}; }}", data_url(svg));
    }
    let _ = writeln!(css, ".cy-orb {{ --cy-icon: {}; }}", data_url(&orb()));
    css
}

fn data_url(svg: &str) -> String {
    let drawing = &svg[svg.find("<svg").expect("an SVG element")..];
    let line = drawing.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.replace("> <", "><").replace('"', "'");
    let line = line.replace('%', "%25").replace('#', "%23");
    format!("url(\"data:image/svg+xml,{line}\")")
}

fn colors(theme: &Theme) -> Vec<(&'static str, Hsla)> {
    // Selected rows and tabs stand on glass, `gain × backdrop + tint`, with a
    // rim adding `edge` over that: here a wash of white or black that takes the
    // tone under each as far. A translucent window is taken over mid grey.
    let glass = SurfaceStyle::Glass(Glass::Regular).spec(theme);
    let window = theme.sidebar_bg();
    let wash = |under: f32, by: f32| {
        let seen = under * window.a + 0.5 * (1. - window.a);
        let by = by * window.a;
        match by > 0. {
            true => bezel::gpui::white().opacity((by / (1. - seen)).min(1.)),
            false => bezel::gpui::black().opacity(-by / seen),
        }
    };
    let pill = |under: f32| under * glass.gain + glass.tint.l * glass.tint.a;
    let row = window.l;
    let track = over(theme.ink(0.06), window.opacity(1. / window.a)).l;
    vec![
        ("window", theme.sidebar_bg()),
        ("content", theme.content_bg()),
        ("content-resting", theme.content_resting_bg()),
        ("surface", theme.surface),
        ("raised", theme.surface_raised),
        ("raised-hover", theme.surface_raised_hover),
        ("overlay", theme.surface_overlay),
        ("input", theme.input_bg),
        ("hover", theme.element_hover),
        ("active", theme.element_active),
        ("track", theme.ink(0.06)),
        ("wash", theme.ink(0.05)),
        ("chip", theme.ink(0.12)),
        ("pill", wash(row, pill(row) - row)),
        ("pill-on-track", wash(track, pill(track) - track)),
        ("pill-rim", wash(pill(row), glass.edge)),
        ("border-faint", theme.border_faint),
        ("border", theme.border),
        ("border-strong", theme.border_strong),
        ("text", theme.text),
        ("muted", theme.text_muted),
        ("faint", theme.text_faint),
        ("dim", theme.text_dim),
        ("solid", theme.solid),
        ("on-solid", theme.on_solid),
        ("accent", theme.accent),
        ("on-accent", theme.on_accent),
        ("danger", theme.danger),
        ("warning", theme.warning),
        ("success", theme.success),
        ("busy", theme.busy),
    ]
}

fn line(css: &mut String, name: &str, value: &str) {
    let _ = writeln!(css, "\t--cy-{name}: {value};");
}

/// `duration curve`, as an `animation` or a `transition` takes them.
fn timing(spec: &motion::MotionSpec) -> String {
    let curve = spec.curve;
    format!(
        "{}ms cubic-bezier({}, {}, {}, {})",
        spec.duration_ms, curve.x1, curve.y1, curve.x2, curve.y2
    )
}

fn hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let byte = |part: f32| (part * 255.).round() as u8;
    let (r, g, b, a) = (byte(rgba.r), byte(rgba.g), byte(rgba.b), byte(rgba.a));
    match a {
        255 => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
    }
}

/// The focusing orb's frames side by side, as a mask: a dot's ink is its
/// coverage.
fn orb() -> String {
    let preset = resolve_preset(OrbState::Focusing, OrbSize::Inline);
    let side = OrbSize::Inline.pixels();
    let mid = side / 2.;
    let width = side * ORB_FRAMES as f32;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{side}\" viewBox=\"0 0 {width} {side}\">"
    );
    let mut frame = Frame::new();
    for at in 0..ORB_FRAMES {
        let t = ORB_SECONDS * at as f32 / ORB_FRAMES as f32;
        draw_mode_into(preset.mode, side, t, &preset.opts, &mut frame);
        let (sin, cos) = (-ORB_TURN * t).sin_cos();
        for dot in &frame.dots {
            let (dx, dy) = (dot.x - mid, dot.y - mid);
            let _ = write!(
                svg,
                "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"{:.2}\" opacity=\"{:.2}\"/>",
                side * at as f32 + mid + dx * cos - dy * sin,
                mid + dx * sin + dy * cos,
                dot.r.max(preset.opts.r_min.unwrap_or(0.3)),
                (1. - dot.white) * dot.a,
            );
        }
    }
    svg.push_str("</svg>");
    svg
}
