use artifact::project::Project as _;
use cydonia_mcp::{
    Server,
    proto::Request,
    rail::{self, PageTarget},
    testing::{invalid, said},
    tools,
};
use protocol::window::{Act, Artboard, Image, Level, Page, Target};
use serde_json::json;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

#[test]
fn screenshot_returns_image_content_for_the_requested_tab() {
    let scratch = crate::common::Scratch::new("browser-screenshot");
    crate::common::Rail::holding(&[scratch.path()]);
    let project = scratch.path().to_path_buf();
    crate::common::Rail::answering(move |request| {
        let rail::Request::Browse(request) = request else {
            return Ok(());
        };
        assert_eq!(request.project, project);
        assert_eq!(request.target, PageTarget::Tab(Some(42)));
        assert_eq!(request.act, Act::Screenshot);
        let mut answer = Page::said("tab 42: https://example.com");
        answer.images.push(Image {
            data: "cGl4ZWxz".into(),
            mime_type: "image/png".into(),
        });
        request.reply.send(Ok(answer)).unwrap();
        Ok(())
    });
    let server = Server::new().mount(tools::browser::looking());
    let response = server
        .handle(
            &Request {
                id: Some(json!(1)),
                method: "tools/call".into(),
                params: Some(json!({"name": "browser_screenshot", "arguments": {"tab": 42}})),
            },
            Some(scratch.path()),
        )
        .unwrap();
    assert!(response.error.is_none());
    assert_eq!(
        response.result.unwrap(),
        json!({"content": [
            {"type": "text", "text": "tab 42: https://example.com"},
            {"type": "image", "data": "cGl4ZWxz", "mimeType": "image/png"}
        ]})
    );
}

#[test]
fn screenshot_uses_the_front_tab_and_reports_capture_failures() {
    let scratch = crate::common::Scratch::new("browser-screenshot-error");
    crate::common::Rail::holding(&[scratch.path()]);
    crate::common::Rail::answering(|request| {
        let rail::Request::Browse(request) = request else {
            return Ok(());
        };
        assert_eq!(request.target, PageTarget::Tab(None));
        assert_eq!(request.act, Act::Screenshot);
        request
            .reply
            .send(Err("page snapshot timed out".into()))
            .unwrap();
        Ok(())
    });
    let response = Server::new()
        .mount(tools::browser::looking())
        .handle(
            &Request {
                id: Some(json!(1)),
                method: "tools/call".into(),
                params: Some(json!({"name": "browser_screenshot"})),
            },
            Some(scratch.path()),
        )
        .unwrap();
    assert!(response.error.is_none());
    assert_eq!(
        response.result.unwrap(),
        json!({
            "content": [{"type": "text", "text": "page snapshot timed out"}],
            "isError": true
        })
    );
}

#[test]
fn debugging_tools_route_expressions_selectors_and_console_filters() {
    let scratch = crate::common::Scratch::new("browser-debugging");
    crate::common::Rail::holding(&[scratch.path()]);
    let cases = [
        (
            "browser_evaluate",
            json!({"script": "Promise.resolve({ready: true})"}),
            Act::Evaluate("Promise.resolve({ready: true})".into()),
        ),
        (
            "browser_inspect",
            json!({"selector": "#hidden-panel"}),
            Act::Inspect(Target::Selector("#hidden-panel".into())),
        ),
        (
            "browser_inspect",
            json!({"element": 0}),
            Act::Inspect(Target::Element(0)),
        ),
        (
            "browser_console",
            json!({"levels": ["warn", "error"], "since": 27}),
            Act::Console {
                levels: vec![Level::Warn, Level::Error],
                since: 27,
            },
        ),
        (
            "browser_console",
            json!({}),
            Act::Console {
                levels: Vec::new(),
                since: 0,
            },
        ),
    ];
    let expected = Arc::new(Mutex::new(
        cases
            .iter()
            .map(|(_, _, act)| act.clone())
            .collect::<VecDeque<_>>(),
    ));
    let pending = expected.clone();
    crate::common::Rail::answering(move |request| {
        let rail::Request::Browse(request) = request else {
            return Ok(());
        };
        assert_eq!(request.target, PageTarget::Tab(Some(7)));
        assert_eq!(request.act, pending.lock().unwrap().pop_front().unwrap());
        request.reply.send(Ok(Page::said("debug result"))).unwrap();
        Ok(())
    });
    let server = Server::new().mount(&tools::browser::TOOLS);
    for (name, mut arguments, _) in cases {
        arguments["tab"] = json!(7);
        assert_eq!(
            said(server.call(name, arguments, Some(scratch.path()))),
            "debug result"
        );
    }
    assert!(expected.lock().unwrap().is_empty());
}

#[test]
fn debugging_tools_reject_ambiguous_targets_and_invalid_filters() {
    let server = Server::new().mount(&tools::browser::TOOLS);
    for (name, arguments) in [
        ("browser_inspect", json!({})),
        (
            "browser_inspect",
            json!({"element": 1, "selector": "button"}),
        ),
        ("browser_inspect", json!({"selector": " "})),
        ("browser_inspect", json!({"element": -1})),
        ("browser_console", json!({"since": -1})),
        ("browser_console", json!({"since": "12"})),
        ("browser_console", json!({"levels": ["warning"]})),
        ("browser_console", json!({"levels": "error"})),
        ("browser_evaluate", json!({"script": "\n "})),
    ] {
        assert!(!invalid(server.call(name, arguments, None)).is_empty());
    }
}

#[test]
fn page_tools_route_an_app_page_and_exclude_other_targets() {
    let scratch = crate::common::Scratch::new("browser-app");
    let project = scratch.path().to_path_buf();
    crate::common::Rail::holding(&[&project]);
    crate::common::Rail::answering(|request| {
        let rail::Request::Browse(request) = request else {
            return Ok(());
        };
        assert_eq!(request.target, PageTarget::App(3));
        assert_eq!(request.act, Act::Click(2));
        request.reply.send(Ok(Page::said("app 3"))).unwrap();
        Ok(())
    });
    let server = Server::new().mount(&tools::browser::TOOLS);
    assert_eq!(
        said(server.call(
            "browser_click",
            json!({"app": 3, "element": 2}),
            Some(&project)
        )),
        "app 3"
    );
    for (name, arguments) in [
        ("browser_read", json!({"app": 3, "tab": 42})),
        (
            "browser_read",
            json!({"app": 3, "canvas": "#5", "node": "a"}),
        ),
        ("browser_read", json!({"app": "Linear"})),
        ("browser_open", json!({"app": 3, "url": "https://a.test"})),
    ] {
        assert!(!invalid(server.call(name, arguments, Some(&project))).is_empty());
    }
}

#[test]
fn page_tools_route_canvas_references_and_keep_tab_targets_exclusive() {
    let scratch = crate::common::Scratch::new("browser-frame");
    let project = scratch.path().to_path_buf();
    crate::common::Rail::holding(&[&project]);
    let server = scratch.server().mount(&tools::browser::TOOLS);
    let canvas = scratch
        .store()
        .create_canvas("Design", &Default::default())
        .unwrap();
    let (number, id) = (canvas.number.unwrap(), canvas.id);
    let named = format!("#{number}");
    crate::common::Rail::answering(move |request| {
        let rail::Request::Browse(request) = request else {
            return Ok(());
        };
        assert_eq!(
            request.target,
            PageTarget::Artboard(Artboard::Frame {
                canvas: id.clone(),
                number,
                node: "preview".into(),
            })
        );
        assert_eq!(request.act, Act::Screenshot);
        request
            .reply
            .send(Ok(Page::said("frame screenshot")))
            .unwrap();
        Ok(())
    });
    assert_eq!(
        said(server.call(
            "browser_screenshot",
            json!({"canvas": named, "node": "preview"}),
            Some(&project),
        )),
        "frame screenshot"
    );
    for arguments in [
        json!({"canvas": named}),
        json!({"node": "preview"}),
        json!({"canvas": named, "node": "preview", "tab": 42}),
    ] {
        assert!(!invalid(server.call("browser_read", arguments, Some(&project))).is_empty());
    }
}

#[test]
fn design_artboards_route_to_browser_commands_and_exclude_other_targets() {
    let scratch = crate::common::Scratch::new("browser-design-artboard");
    let project = scratch.path().to_path_buf();
    crate::common::Rail::holding(&[&project]);
    let server = scratch.server().mount(&tools::browser::TOOLS);
    let design = scratch.store().create_design("Settings").unwrap();
    let (number, id) = (design.number.unwrap(), design.id);
    let named = format!("#{number}");
    crate::common::Rail::answering(move |request| {
        let rail::Request::Browse(request) = request else {
            return Ok(());
        };
        assert_eq!(
            request.target,
            PageTarget::Artboard(Artboard::Design {
                design: id.clone(),
                number,
                artboard: "preview".into(),
            })
        );
        assert_eq!(request.act, Act::Inspect(Target::Selector("#title".into())));
        request
            .reply
            .send(Ok(Page::said("design element")))
            .unwrap();
        Ok(())
    });
    assert_eq!(
        said(server.call(
            "browser_inspect",
            json!({"design": named, "artboard": "preview", "selector": "#title"}),
            Some(&project),
        )),
        "design element"
    );
    for arguments in [
        json!({"design": named}),
        json!({"artboard": "preview"}),
        json!({"design": named, "artboard": "preview", "tab": 42}),
        json!({"design": named, "artboard": "preview", "canvas": "#5", "node": "frame"}),
    ] {
        assert!(!invalid(server.call("browser_read", arguments, Some(&project))).is_empty());
    }
}
