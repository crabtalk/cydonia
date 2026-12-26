//! A design as a PowerPoint file: a slide per artboard, its page's picture
//! without its text as the slide's background, and the text over it in boxes
//! that can be edited. Speaker notes are the slides' notes.

use crate::web::Viewport;
use serde::Deserialize;
use std::{
    fmt::Write as _,
    io::{Cursor, Write as _},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// The EMUs a page's pixel is: 1920 × 1080 is PowerPoint's own widescreen
/// slide, and 1440 × 1080 its 4:3 one.
const EMU: f64 = 6350.;
/// The hundredths of a point a page's pixel is, at [`EMU`].
const CENTIPOINTS: f64 = 50.;
/// How much wider than its text a box that does not wrap is made: Quick Look
/// wraps it all the same, and the font may be drawn wider than the page's.
const SLACK: f64 = 0.2;
const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NAMESPACES: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const RELATION: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CONTENT: &str = "application/vnd.openxmlformats-officedocument.presentationml";
const COLORS: &str = r#"bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink""#;
/// The group a shape tree begins with.
const TREE: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;
/// The notes page, portrait, in EMUs.
const NOTES_PAGE: (u32, u32) = (6858000, 9144000);

pub struct Slide {
    pub title: String,
    /// The page as a PNG, without the text of `texts`.
    pub picture: Vec<u8>,
    pub texts: Vec<Text>,
    pub note: String,
}

/// A block of a page's text, in the page's pixels.
#[derive(Clone, Debug, Deserialize)]
pub struct Text {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Whether it runs over more than one line, wrapped to its width.
    pub wraps: bool,
    pub align: Align,
    /// The height of a line against its font's own.
    pub leading: f64,
    pub runs: Vec<Run>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

/// Text in one style. A newline breaks the line.
#[derive(Clone, Debug, Deserialize)]
pub struct Run {
    pub text: String,
    pub font: String,
    pub size: f64,
    /// Red, green and blue.
    pub color: [u8; 3],
    pub alpha: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// The space added between characters.
    pub spacing: f64,
}

impl Align {
    fn code(self) -> &'static str {
        match self {
            Self::Left => "l",
            Self::Center => "ctr",
            Self::Right => "r",
            Self::Justify => "just",
        }
    }
}

impl Run {
    fn write(&self, out: &mut String) {
        let mut look = format!(
            r#"lang="en-US" sz="{}" b="{}" i="{}""#,
            ((self.size * CENTIPOINTS).round() as i64).clamp(100, 400_000),
            u8::from(self.bold),
            u8::from(self.italic),
        );
        if self.underline {
            look.push_str(r#" u="sng""#);
        }
        if self.strike {
            look.push_str(r#" strike="sngStrike""#);
        }
        let spacing = (self.spacing * CENTIPOINTS).round() as i64;
        if spacing != 0 {
            let _ = write!(look, r#" spc="{}""#, spacing.clamp(-400_000, 400_000));
        }
        let [red, green, blue] = self.color;
        let alpha = (self.alpha.clamp(0., 1.) * 100_000.).round() as u32;
        let font = escape(&self.font);
        let style = format!(
            r#"<a:solidFill><a:srgbClr val="{red:02X}{green:02X}{blue:02X}"><a:alpha val="{alpha}"/></a:srgbClr></a:solidFill><a:latin typeface="{font}"/><a:ea typeface="{font}"/><a:cs typeface="{font}"/>"#
        );
        for (line, text) in self.text.split('\n').enumerate() {
            if line > 0 {
                let _ = write!(out, "<a:br><a:rPr {look}>{style}</a:rPr></a:br>");
            }
            if !text.is_empty() {
                let _ = write!(
                    out,
                    "<a:r><a:rPr {look}>{style}</a:rPr><a:t>{}</a:t></a:r>",
                    escape(text)
                );
            }
        }
    }
}

impl Text {
    fn write(&self, id: usize, out: &mut String) {
        let wrap = if self.wraps { "square" } else { "none" };
        let leading = (self.leading * 100_000.).round().clamp(1_000., 1_000_000.) as u32;
        let slack = if self.wraps { 0. } else { self.width * SLACK };
        let x = match self.align {
            Align::Left | Align::Justify => self.x,
            Align::Center => self.x - slack / 2.,
            Align::Right => self.x - slack,
        };
        let _ = write!(
            out,
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Text {id}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="{wrap}" lIns="0" tIns="0" rIns="0" bIns="0" anchor="ctr"><a:noAutofit/></a:bodyPr><a:lstStyle/><a:p><a:pPr algn="{}"><a:lnSpc><a:spcPct val="{leading}"/></a:lnSpc></a:pPr>"#,
            emu(x),
            emu(self.y),
            emu(self.width + slack).max(0),
            emu(self.height).max(0),
            self.align.code(),
        );
        for run in &self.runs {
            run.write(out);
        }
        out.push_str("</a:p></p:txBody></p:sp>");
    }
}

impl Slide {
    fn page(&self) -> String {
        let mut texts = String::new();
        for (at, text) in self.texts.iter().enumerate() {
            text.write(at + 2, &mut texts);
        }
        format!(
            r#"{HEAD}<p:sld {NAMESPACES}><p:cSld name="{}"><p:bg><p:bgPr><a:blipFill dpi="0" rotWithShape="1"><a:blip r:embed="rId2"/><a:srcRect/><a:stretch><a:fillRect/></a:stretch></a:blipFill><a:effectLst/></p:bgPr></p:bg><p:spTree>{TREE}{texts}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#,
            escape(&self.title)
        )
    }

    fn notes(&self) -> String {
        let lines: String = self
            .note
            .lines()
            .map(|line| match line.is_empty() {
                true => "<a:p/>".to_owned(),
                false => format!(
                    r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{}</a:t></a:r></a:p>"#,
                    escape(line)
                ),
            })
            .collect();
        format!(
            r#"{HEAD}<p:notes {NAMESPACES}><p:cSld><p:spTree>{TREE}<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{lines}</p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#
        )
    }
}

/// `slides`, each a page of `viewport`, as one `.pptx` file.
pub fn write(viewport: Viewport, slides: &[Slide]) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(!slides.is_empty(), "there is no slide to write");
    let size = (
        emu(f64::from(viewport.width)),
        emu(f64::from(viewport.height)),
    );
    let noted = slides.iter().any(|slide| !slide.note.trim().is_empty());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut part = |path: &str, source: &str| -> anyhow::Result<()> {
        zip.start_file(path, packed)?;
        zip.write_all(source.as_bytes())?;
        Ok(())
    };

    let mut types = vec![
        ("presentation".to_owned(), "presentation.main"),
        ("slideMasters/slideMaster1".to_owned(), "slideMaster"),
        ("slideLayouts/slideLayout1".to_owned(), "slideLayout"),
    ];
    let mut listed = String::new();
    let mut relations = vec![
        ("slideMaster", "slideMasters/slideMaster1.xml".to_owned()),
        ("theme", "theme/theme1.xml".to_owned()),
    ];
    for (at, slide) in slides.iter().enumerate() {
        let n = at + 1;
        relations.push(("slide", format!("slides/slide{n}.xml")));
        let _ = write!(
            listed,
            r#"<p:sldId id="{}" r:id="rId{}"/>"#,
            256 + at,
            relations.len()
        );
        types.push((format!("slides/slide{n}"), "slide"));
        part(&format!("ppt/slides/slide{n}.xml"), &slide.page())?;
        let mut of_slide = vec![
            ("slideLayout", "../slideLayouts/slideLayout1.xml".to_owned()),
            ("image", format!("../media/image{n}.png")),
        ];
        if !slide.note.trim().is_empty() {
            of_slide.push(("notesSlide", format!("../notesSlides/notesSlide{n}.xml")));
            types.push((format!("notesSlides/notesSlide{n}"), "notesSlide"));
            part(
                &format!("ppt/notesSlides/notesSlide{n}.xml"),
                &slide.notes(),
            )?;
            part(
                &format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"),
                &related(&[
                    ("notesMaster", "../notesMasters/notesMaster1.xml".to_owned()),
                    ("slide", format!("../slides/slide{n}.xml")),
                ]),
            )?;
        }
        part(
            &format!("ppt/slides/_rels/slide{n}.xml.rels"),
            &related(&of_slide),
        )?;
    }
    let mut notes_master = String::new();
    if noted {
        relations.push(("notesMaster", "notesMasters/notesMaster1.xml".to_owned()));
        notes_master = format!(
            r#"<p:notesMasterIdLst><p:notesMasterId r:id="rId{}"/></p:notesMasterIdLst>"#,
            relations.len()
        );
        types.push(("notesMasters/notesMaster1".to_owned(), "notesMaster"));
        part("ppt/notesMasters/notesMaster1.xml", &notes_page(size))?;
        part(
            "ppt/notesMasters/_rels/notesMaster1.xml.rels",
            &related(&[("theme", "../theme/theme2.xml".to_owned())]),
        )?;
        part("ppt/theme/theme2.xml", &theme())?;
    }

    let mut overrides: String = types
        .iter()
        .map(|(path, kind)| {
            format!(r#"<Override PartName="/ppt/{path}.xml" ContentType="{CONTENT}.{kind}+xml"/>"#)
        })
        .collect();
    for n in 1..=1 + usize::from(noted) {
        let _ = write!(
            overrides,
            r#"<Override PartName="/ppt/theme/theme{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#
        );
    }
    part(
        "[Content_Types].xml",
        &format!(
            r#"{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/>{overrides}</Types>"#
        ),
    )?;
    part(
        "_rels/.rels",
        &related(&[("officeDocument", "ppt/presentation.xml".to_owned())]),
    )?;
    let ((width, height), (notes_width, notes_height)) = (size, NOTES_PAGE);
    part(
        "ppt/presentation.xml",
        &format!(
            r#"{HEAD}<p:presentation {NAMESPACES}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>{notes_master}<p:sldIdLst>{listed}</p:sldIdLst><p:sldSz cx="{width}" cy="{height}"/><p:notesSz cx="{notes_width}" cy="{notes_height}"/></p:presentation>"#
        ),
    )?;
    part("ppt/_rels/presentation.xml.rels", &related(&relations))?;
    part(
        "ppt/slideMasters/slideMaster1.xml",
        &format!(
            r#"{HEAD}<p:sldMaster {NAMESPACES}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>{TREE}</p:spTree></p:cSld><p:clrMap {COLORS}/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle/><p:bodyStyle/><p:otherStyle/></p:txStyles></p:sldMaster>"#
        ),
    )?;
    part(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        &related(&[
            ("slideLayout", "../slideLayouts/slideLayout1.xml".to_owned()),
            ("theme", "../theme/theme1.xml".to_owned()),
        ]),
    )?;
    part(
        "ppt/slideLayouts/slideLayout1.xml",
        &format!(
            r#"{HEAD}<p:sldLayout {NAMESPACES} type="blank" preserve="1"><p:cSld name="Blank"><p:spTree>{TREE}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#
        ),
    )?;
    part(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        &related(&[("slideMaster", "../slideMasters/slideMaster1.xml".to_owned())]),
    )?;
    part("ppt/theme/theme1.xml", &theme())?;

    for (at, slide) in slides.iter().enumerate() {
        zip.start_file(format!("ppt/media/image{}.png", at + 1), stored)?;
        zip.write_all(&slide.picture)?;
    }
    Ok(zip.finish()?.into_inner())
}

fn emu(pixels: f64) -> i64 {
    (pixels * EMU).round() as i64
}

/// A part's relationships, `rId1` first: what each is, and where.
fn related(targets: &[(&str, String)]) -> String {
    let rows: String = targets
        .iter()
        .enumerate()
        .map(|(at, (kind, target))| {
            format!(
                r#"<Relationship Id="rId{}" Type="{RELATION}/{kind}" Target="{target}"/>"#,
                at + 1
            )
        })
        .collect();
    format!(
        r#"{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rows}</Relationships>"#
    )
}

/// The notes master: a slide of `size` over its notes.
fn notes_page((width, height): (i64, i64)) -> String {
    let (page_width, page_height) = (i64::from(NOTES_PAGE.0), i64::from(NOTES_PAGE.1));
    let (margin, top) = (page_width / 10, page_height / 12);
    let (room, half) = (page_width - 2 * margin, page_height * 5 / 12);
    let (shown_width, shown_height) = match room * height > half * width {
        true => (half * width / height, half),
        false => (room, room * height / width),
    };
    let left = (page_width - shown_width) / 2;
    let below = page_height / 2 + top / 2;
    format!(
        r#"{HEAD}<p:notesMaster {NAMESPACES}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>{TREE}<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg" idx="2"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="{left}" y="{top}"/><a:ext cx="{shown_width}" cy="{shown_height}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/><a:ln w="12700"><a:solidFill><a:prstClr val="black"/></a:solidFill></a:ln></p:spPr></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" sz="quarter" idx="3"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="{margin}" y="{below}"/><a:ext cx="{room}" cy="{half}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>Notes</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld><p:clrMap {COLORS}/><p:notesStyle/></p:notesMaster>"#
    )
}

fn theme() -> String {
    let colors: String = [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "44546A"),
        ("lt2", "E7E6E6"),
        ("accent1", "4472C4"),
        ("accent2", "ED7D31"),
        ("accent3", "A5A5A5"),
        ("accent4", "FFC000"),
        ("accent5", "5B9BD5"),
        ("accent6", "70AD47"),
        ("hlink", "0563C1"),
        ("folHlink", "954F72"),
    ]
    .iter()
    .map(|(name, color)| format!(r#"<a:{name}><a:srgbClr val="{color}"/></a:{name}>"#))
    .collect();
    let font = r#"<a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/>"#;
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#.repeat(3);
    let line =
        r#"<a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>"#.repeat(3);
    let effect = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        r#"{HEAD}<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Cydonia"><a:themeElements><a:clrScheme name="Cydonia">{colors}</a:clrScheme><a:fontScheme name="Cydonia"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="Cydonia"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{line}</a:lnStyleLst><a:effectStyleLst>{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    )
}

/// `text` as XML holds it. Control characters, which XML 1.0 has no form
/// for, are dropped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push(' '),
            '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}
