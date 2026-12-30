use crate::view::kit::web::app::{File, Fit, guarded, policy};
use protocol::app::{Page, Reach};

#[test]
fn a_page_reaches_only_what_it_declares() {
    let closed = policy(&Reach::default());
    for held in [
        "default-src 'none'",
        "connect-src 'none'",
        "frame-src 'none'",
        "form-action 'none'",
    ] {
        assert!(closed.contains(held), "{closed}");
    }
    let declared = policy(&Reach {
        connect: [
            "https://a.test",
            "wss://*.b.test:8080",
            "c.test",
            "https://d.test; script-src *",
            "file:///",
            "cydonia-file://1",
            "'unsafe-eval'",
        ]
        .map(str::to_owned)
        .to_vec(),
        ..Reach::default()
    });
    assert!(
        declared.contains("connect-src https://a.test wss://*.b.test:8080 c.test;"),
        "{declared}"
    );
}

#[test]
fn a_file_of_a_page_is_named_without_a_path() {
    for (uri, name) in [
        ("file:///export.json", "export.json"),
        ("ui://up/reports/Q4%20Report.pdf?v=2", "Q4 Report.pdf"),
        ("file:///..%2F..%2F.zshrc", "-..-.zshrc"),
        ("file:///.zshrc", "zshrc"),
        ("file:///a/..", "download"),
        ("file:///", "download"),
    ] {
        assert_eq!(File::name(uri), name, "{uri}");
    }
}

#[test]
fn a_page_is_held_to_its_policy_before_anything_in_it_runs() {
    for (html, before) in [
        ("<!DOCTYPE html><script>1</script>", "<!DOCTYPE html>"),
        (
            "<!-- <script> -->\n<!doctype html><script>1</script>",
            "<!doctype html>",
        ),
        ("<script>1</script><!doctype html>", ""),
        ("<!doctype", ""),
    ] {
        let page = Page {
            html: html.to_owned(),
            reach: Reach::default(),
            border: None,
        };
        let guarded = guarded(&page, Fit::Column);
        let rest = guarded.strip_prefix(before).unwrap();
        assert!(
            rest.starts_with(
                "<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\""
            ),
            "{guarded}"
        );
    }
}
