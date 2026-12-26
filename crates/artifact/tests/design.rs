use cydonia_artifact::{
    design::{Artboard, Cell, Design},
    project::Project,
    testing::Scratch,
};
use std::path::Path;

#[test]
fn legacy_pages_load_as_artboards_without_review_status() {
    let design: Design = toml::from_str(
        r#"
title = "Settings"

[[pages]]
id = "account"
title = "Account"

[pages.review]
revision = "first"
status = "approved"
"#,
    )
    .unwrap();

    assert_eq!(design.artboards[0].path(), Path::new("account/index.html"));
    let written = toml::to_string(&design).unwrap();
    assert!(written.contains("[[artboards]]"));
    assert!(!written.contains("pages"));
    assert!(!written.contains("review"));
}

#[test]
fn artboards_are_added_and_removed() {
    adds_and_removes(&Scratch::new("design-artboards").store());
}

fn adds_and_removes(store: &impl Project) {
    let mut design = store.create_design("Settings").unwrap();
    let first = store.add_design_artboard(&mut design, "Account").unwrap();
    let second = store.add_design_artboard(&mut design, "Billing").unwrap();
    let titles = |design: &Design| {
        design
            .artboards
            .iter()
            .map(|artboard| artboard.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles(&store.design(&design.id).unwrap()),
        ["Account", "Billing"]
    );

    store
        .remove_design_artboard(&mut design, &first.id)
        .unwrap();
    assert_eq!(design.artboards, std::slice::from_ref(&second));
    assert_eq!(titles(&store.design(&design.id).unwrap()), ["Billing"]);
    assert!(
        store
            .remove_design_artboard(&mut design, &first.id)
            .is_err()
    );
}

#[test]
fn a_removed_artboard_takes_its_folder() {
    let scratch = Scratch::new("design-artboard-folder");
    let store = scratch.store();
    let mut design = store.create_design("Settings").unwrap();
    let artboard = store.add_design_artboard(&mut design, "Account").unwrap();
    let folder = store.design_dir(&design.id).unwrap().join(&artboard.id);
    std::fs::write(folder.join("index.html"), "<p>Account</p>").unwrap();

    store
        .remove_design_artboard(&mut design, &artboard.id)
        .unwrap();
    assert!(!folder.exists());
}

#[test]
fn artboards_without_cells_follow_one_another_and_never_share_one() {
    let artboard = |id: &str, row: Option<u32>, column: Option<u32>| Artboard {
        row,
        column,
        ..Artboard::new(id.into(), id)
    };
    let cell = |row, column| Cell { row, column };
    let legacy = Design {
        artboards: vec![artboard("a", None, None), artboard("b", None, None)],
        ..Design::default()
    };
    assert_eq!(legacy.cells(), [cell(0, 0), cell(0, 1)]);

    let mixed = Design {
        artboards: vec![
            artboard("a", None, None),
            artboard("b", Some(0), Some(0)),
            artboard("c", Some(1), None),
            artboard("d", None, None),
            artboard("e", Some(1), Some(0)),
        ],
        ..Design::default()
    };
    assert_eq!(
        mixed.cells(),
        [cell(0, 1), cell(0, 0), cell(1, 1), cell(1, 2), cell(1, 0)]
    );
}

#[test]
fn placing_an_artboard_makes_room_along_its_row_and_is_saved() {
    let store = Scratch::new("design-cells").store();
    let mut design = store.create_design("Settings").unwrap();
    for title in ["Home", "Pricing", "Sign in"] {
        store.add_design_artboard(&mut design, title).unwrap();
    }
    let sign_in = design.artboards[2].id.clone();
    design.place(&sign_in, Cell { row: 0, column: 0 });
    store.save_design(&mut design).unwrap();

    let cell = |row, column| Cell { row, column };
    let saved = store.design(&design.id).unwrap();
    assert_eq!(saved.cells(), [cell(0, 1), cell(0, 2), cell(0, 0)]);

    let mut saved = saved;
    saved.place(&sign_in, cell(1, 0));
    assert_eq!(saved.cells(), [cell(0, 1), cell(0, 2), cell(1, 0)]);
}

/// A design exports as static site files: each artboard's directory as it is,
/// named after its title, under a root `index.html` that frames them all; and
/// one artboard alone with its `index.html` at the root. The ZIP holds what
/// the folder would.
#[test]
fn a_design_exports_as_site_files() {
    use cydonia_artifact::design::Package;
    let scratch = Scratch::new("design-export");
    let store = scratch.store();
    let mut design = store.create_design("Settings").unwrap();
    let account = store.add_design_artboard(&mut design, "Account").unwrap();
    let billing = store.add_design_artboard(&mut design, "Account").unwrap();
    let dir = store.design_dir(&design.id).unwrap();
    std::fs::write(dir.join(&account.id).join("index.html"), "<p>Account</p>").unwrap();
    std::fs::create_dir_all(dir.join(&account.id).join("css")).unwrap();
    std::fs::write(dir.join(&account.id).join("css/site.css"), "p{}").unwrap();
    std::fs::write(dir.join(&billing.id).join("index.html"), "<p>Billing</p>").unwrap();

    let out = scratch.path().join("out");
    let site = out.join("site");
    design.export(&dir, None, &site, Package::Folder).unwrap();
    let index = std::fs::read_to_string(site.join("index.html")).unwrap();
    assert!(index.contains("src=\"account/index.html\""), "{index}");
    assert!(index.contains("src=\"account-2/index.html\""), "{index}");
    assert_eq!(
        std::fs::read_to_string(site.join("account/css/site.css")).unwrap(),
        "p{}"
    );
    assert_eq!(
        std::fs::read_to_string(site.join("account-2/index.html")).unwrap(),
        "<p>Billing</p>"
    );
    assert!(
        design.export(&dir, None, &site, Package::Folder).is_err(),
        "an export does not write over what is there"
    );

    let one = out.join("one");
    design
        .export(&dir, Some(&account.id), &one, Package::Folder)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(one.join("index.html")).unwrap(),
        "<p>Account</p>"
    );
    assert!(one.join("css/site.css").is_file());

    let zipped = out.join("site.zip");
    design.export(&dir, None, &zipped, Package::Zip).unwrap();
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zipped).unwrap()).unwrap();
    let mut names: Vec<String> = archive
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "account-2/index.html",
            "account/css/site.css",
            "account/index.html",
            "index.html"
        ]
    );
    let mut page = String::new();
    std::io::Read::read_to_string(
        &mut archive.by_name("account/index.html").unwrap(),
        &mut page,
    )
    .unwrap();
    assert_eq!(page, "<p>Account</p>");
}

/// A standalone page opens with nothing beside it: what the artboard loads
/// from its own directory is written into the page, what is on the web stays
/// a link, and what is missing is named back. A whole design is one page with
/// each artboard written into its frame.
#[test]
fn an_artboard_exports_as_one_standalone_page() {
    use cydonia_artifact::design::Package;
    let scratch = Scratch::new("design-standalone");
    let store = scratch.store();
    let mut design = store.create_design("Settings").unwrap();
    let account = store.add_design_artboard(&mut design, "Account").unwrap();
    let dir = store.design_dir(&design.id).unwrap();
    let board = dir.join(&account.id);
    std::fs::create_dir_all(board.join("css")).unwrap();
    std::fs::write(
        board.join("index.html"),
        r#"<!doctype html><html><head>
<link rel="stylesheet" href="css/site.css">
<link rel="stylesheet" href="https://example.com/font.css">
<script src="app.js"></script>
</head><body><img src="logo.png" alt=""><img src="gone.png" alt=""><a href="other.html">next</a></body></html>"#,
    )
    .unwrap();
    std::fs::write(
        board.join("css/site.css"),
        "@import \"base.css\";\nbody{background:url(../bg.png)}",
    )
    .unwrap();
    std::fs::write(board.join("css/base.css"), "p{margin:0}").unwrap();
    std::fs::write(board.join("app.js"), "console.log('</script>')").unwrap();
    std::fs::write(board.join("logo.png"), [137, 80, 78, 71]).unwrap();
    std::fs::write(board.join("bg.png"), [1, 2, 3]).unwrap();

    let out = scratch.path().join("account.html");
    let left = design
        .export(&dir, Some(&account.id), &out, Package::Html)
        .unwrap();
    let page = std::fs::read_to_string(&out).unwrap();
    assert!(page.contains("<style>p{margin:0}"), "{page}");
    assert!(
        page.contains("url(\"data:image/png;base64,AQID\")"),
        "{page}"
    );
    assert!(
        page.contains("src=\"data:image/png;base64,iVBORw==\""),
        "{page}"
    );
    assert!(page.contains("console.log('<\\/script>')"), "{page}");
    assert!(page.contains("https://example.com/font.css"), "{page}");
    assert!(page.contains("href=\"other.html\""), "{page}");
    assert!(!page.contains("css/site.css"), "{page}");
    assert_eq!(left, ["gone.png"]);

    let whole = scratch.path().join("settings.html");
    design.export(&dir, None, &whole, Package::Html).unwrap();
    let page = std::fs::read_to_string(&whole).unwrap();
    assert!(page.contains("srcdoc=\""), "{page}");
    assert!(page.contains("data:image/png;base64,iVBORw=="), "{page}");
}

/// Each artboard's one-page PDF joins into one document, a page per artboard
/// in the order given.
#[test]
fn artboard_pages_join_into_one_pdf() {
    use cydonia_artifact::design::pdf;
    use lopdf::{Document, Object, dictionary};
    let page = |width: i64| {
        let mut document = Document::with_version("1.7");
        let tree = document.new_object_id();
        let content = document.add_object(lopdf::Stream::new(dictionary! {}, Vec::new()));
        let leaf = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => tree,
            "MediaBox" => vec![0.into(), 0.into(), width.into(), 100.into()],
            "Contents" => content,
        });
        document.objects.insert(
            tree,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![leaf.into()],
                "Count" => 1,
            }),
        );
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        document.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        bytes
    };
    let joined = pdf::join(vec![page(300), page(500)]).unwrap();
    let document = Document::load_mem(&joined).unwrap();
    let widths: Vec<i64> = document
        .get_pages()
        .values()
        .map(|id| {
            let page = document.get_dictionary(*id).unwrap();
            page.get(b"MediaBox").unwrap().as_array().unwrap()[2]
                .as_i64()
                .unwrap()
        })
        .collect();
    assert_eq!(widths, [300, 500]);

    let one = page(300);
    assert_eq!(pdf::join(vec![one.clone()]).unwrap(), one);
}

/// A deck opens in a presentation app only where every part it names is
/// there; its text is kept as text, its notes on their own slide alone.
#[test]
fn slides_are_written_as_a_whole_presentation() {
    use cydonia_artifact::{
        design::pptx::{self, Align, Run, Slide, Text},
        web::Viewport,
    };
    use std::io::Read as _;
    let slide = |title: &str, note: &str| Slide {
        title: title.into(),
        picture: vec![1, 2, 3],
        texts: vec![Text {
            x: 96.,
            y: 48.,
            width: 400.,
            height: 60.,
            wraps: false,
            align: Align::Left,
            leading: 1.,
            runs: vec![Run {
                text: "Ships & \u{1}lands".into(),
                font: "Arial".into(),
                size: 48.,
                color: [255, 0, 16],
                alpha: 1.,
                bold: true,
                italic: false,
                underline: false,
                strike: false,
                spacing: 0.,
            }],
        }],
        note: note.into(),
    };
    let slides = [slide("One", ""), slide("Two", "Say <this>")];
    let bytes = pptx::write(Viewport::WIDESCREEN, &slides).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let names: Vec<String> = archive
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect();
    let mut read = |name: &str| {
        let mut text = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    };
    for rels in names.iter().filter(|name| name.ends_with(".rels")) {
        let base = Path::new(rels).parent().unwrap().parent().unwrap();
        for target in read(rels).split("Target=\"").skip(1) {
            let target = target.split('"').next().unwrap();
            let named = match target.strip_prefix("../") {
                Some(target) => base.parent().unwrap().join(target),
                None => base.join(target),
            };
            assert!(
                names.iter().any(|name| Path::new(name) == named),
                "{rels} names {target}"
            );
        }
    }
    assert!(read("ppt/presentation.xml").contains(r#"cx="12192000" cy="6858000""#));
    let page = read("ppt/slides/slide1.xml");
    assert!(page.contains("<a:t>Ships &amp; lands</a:t>"));
    assert!(page.contains(r#"sz="2400""#));
    assert!(!names.contains(&"ppt/notesSlides/notesSlide1.xml".to_owned()));
    assert!(read("ppt/notesSlides/notesSlide2.xml").contains("Say &lt;this&gt;"));
    assert!(pptx::write(Viewport::WIDESCREEN, &[]).is_err());
}
