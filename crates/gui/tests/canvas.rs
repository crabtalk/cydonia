use artifact::{
    project::{Project as _, fs::Project as Store},
    testing::Scratch,
};
use bezel::{
    gpui,
    gpui::{AppContext as _, Entity, TestAppContext},
};
use canvas::{Canvas, CanvasView, Change, layout};
use cydonia_gui::model::{canvas::Canvas as HeldCanvas, host::Host};
use futures::FutureExt as _;
use protocol::{canvas::Event, canvases::Handler as _, projects::Handler as _};
use runtime::Runtime;

/// A canvas the runtime holds in a project it has open, and the window's
/// hold on it.
fn open(cx: &mut TestAppContext) -> (Store, Scratch, Entity<HeldCanvas>) {
    cx.executor().allow_parking();
    let scratch = Scratch::new("canvas");
    let root = scratch.path().to_path_buf();
    let store = Store::new(&root);
    let document = Canvas::parse(r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"original"}]}"#).unwrap();
    cx.update(|cx| Host::install(Runtime::load(), cx));
    let held = cx.update(|cx| {
        let path = root.clone();
        let made = Host::local(cx, |runtime| {
            runtime.open_project(path.clone());
            runtime
                .canvases()
                .create(path, "Map".into(), document)
                .unwrap()
        });
        let root = root.clone();
        cx.new(|cx| {
            HeldCanvas::new(
                made.into(),
                cydonia_gui::model::project::Machine::Local,
                root,
                cx,
            )
        })
    });
    (store, scratch, held)
}

/// Let every write land, and answer the canvases' events since the last
/// take.
fn settle(cx: &mut TestAppContext) -> Vec<Event> {
    cx.update(|cx| {
        Host::settle(cx);
        Host::take_canvases(cx)
            .into_iter()
            .map(|(_, event)| event)
            .collect()
    })
}

#[gpui::test]
fn edits_autosave_and_reach_another_pane(cx: &mut TestAppContext) {
    let (store, _scratch, held) = open(cx);
    let document = held.read_with(cx, |held, _| held.document.clone());
    let (first, second) = cx.update(|cx| {
        (
            cx.new(|cx| CanvasView::for_document(document.clone(), layout::FREE, cx)),
            cx.new(|cx| CanvasView::for_document(document.clone(), layout::FREE, cx)),
        )
    });
    first.update(cx, |view, cx| {
        view.update_editor(cx, |editor| {
            editor.select(Some("a".into()));
            editor.nudge(layout::Arrow::Right);
        })
    });
    cx.run_until_parked();
    settle(cx);
    let id = held.read_with(cx, |held, _| {
        assert!(held.error.is_none());
        held.record.id.clone()
    });
    assert_eq!(store.canvas(&id).unwrap().document.nodes[0].x, 8);
    second.read_with(cx, |view, _| {
        assert_eq!(view.editor().canvas().nodes[0].x, 8)
    });
}

#[gpui::test]
fn stale_saves_preserve_the_local_document_until_the_user_chooses(cx: &mut TestAppContext) {
    let (store, _scratch, held) = open(cx);
    let id = held.read_with(cx, |held, _| held.record.id.clone());
    let mut external = store.canvas(&id).unwrap();
    external.document.nodes[0].text = Some("external".into());
    store.save_canvas(&mut external).unwrap();
    let document = held.read_with(cx, |held, _| held.document.clone());
    let mut node = document.read_with(cx, |document, _| document.nodes[0].clone());
    node.text = Some("local".into());
    document.update(cx, |document, cx| {
        document.edit(vec![Change::UpdateNode { node }], cx)
    });
    cx.run_until_parked();
    let refused = settle(cx)
        .into_iter()
        .any(|event| matches!(event, Event::Refused { canvas, .. } if canvas.id == id));
    assert!(refused);
    held.update(cx, |held, cx| held.refused(cx));
    assert_eq!(
        store.canvas(&id).unwrap().document.nodes[0].text.as_deref(),
        Some("external")
    );
    held.update(cx, |held, cx| held.adopt(external, cx));
    held.read_with(cx, |held, cx| {
        assert!(held.error.is_some());
        assert_eq!(
            held.document.read(cx).nodes[0].text.as_deref(),
            Some("local")
        );
    });
    held.update(cx, |held, cx| held.keep(cx));
    settle(cx);
    assert_eq!(
        store.canvas(&id).unwrap().document.nodes[0].text.as_deref(),
        Some("local")
    );
    held.read_with(cx, |held, _| assert!(held.error.is_none()));
}

#[gpui::test]
fn converting_a_card_creates_an_article_and_keeps_canvas_undo(cx: &mut TestAppContext) {
    let (store, _scratch, held) = open(cx);
    let document = held.read_with(cx, |held, _| held.document.clone());
    let pane = cx.update(|cx| cx.new(|cx| CanvasView::for_document(document, layout::FREE, cx)));
    let article = held.update(cx, |held, cx| held.convert_to_article("a", "project", cx));
    cx.run_until_parked();
    let article = article.now_or_never().unwrap().unwrap();
    assert_eq!(store.read_article(&article.id).unwrap(), "original");
    held.read_with(cx, |held, cx| {
        let node = &held.document.read(cx).nodes[0];
        assert_eq!(node.kind, "link");
        assert!(node.text.is_none());
        assert!(
            node.url
                .as_deref()
                .unwrap()
                .starts_with("cydonia://project#")
        );
        assert_eq!((node.width, node.height), (200, 100));
    });
    pane.update(cx, |pane, cx| {
        pane.update_editor(cx, |editor| {
            editor.undo();
        })
    });
    cx.run_until_parked();
    held.read_with(cx, |held, _| {
        assert_eq!(
            held.record.document.nodes[0].text.as_deref(),
            Some("original")
        )
    });
    assert_eq!(store.read_article(&article.id).unwrap(), "original");
}

/// A canvas changed in the runtime since the window last took it refuses
/// the conversion, and no article is left behind.
#[gpui::test]
fn failed_conversion_keeps_the_text_and_does_not_leave_an_article(cx: &mut TestAppContext) {
    let (store, scratch, held) = open(cx);
    let root = scratch.path().to_path_buf();
    let id = held.read_with(cx, |held, _| held.record.id.clone());
    cx.update(|cx| {
        Host::local(cx, |runtime| {
            runtime.canvases().rename(root, id, "another writer".into())
        })
    });
    let converted = held.update(cx, |held, cx| held.convert_to_article("a", "project", cx));
    cx.run_until_parked();
    assert!(converted.now_or_never().unwrap().is_err());
    cx.update(|cx| cx.global::<Host>().runtime.settle_writes());
    assert!(store.articles().is_empty());
    held.read_with(cx, |held, cx| {
        assert_eq!(
            held.document.read(cx).nodes[0].text.as_deref(),
            Some("original")
        )
    });
}
