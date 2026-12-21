use super::*;
use crate::model::workspace::Workspace;
use artifact::{
    project::{Project as _, fs},
    testing::Scratch,
};
use bezel::gpui;

#[gpui::test]
fn archived_article_releases_its_editor_and_reopens_from_disk(cx: &mut gpui::TestAppContext) {
    use crate::model::{settings::Settings, state};
    cx.update(|cx| bezel::theme::Theme::install(bezel::theme::Appearance::Light, cx));
    let scratch = Scratch::new("archive-article");
    let path = scratch.path().to_path_buf();
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), state::State::default(), cx));
    let made = fs::Project::new(&path)
        .create_article("Durable article text")
        .unwrap();
    workspace.update(cx, |workspace, cx| {
        workspace.open_project(path.clone(), cx);
        let ix = workspace.projects[0].article_ix(&made.id).unwrap();
        workspace.open_article(0, ix, cx);
        cx.global::<Host>().runtime.settle_writes();
        workspace.take_events(cx);
        let content = workspace.projects[0].articles[ix].path.clone();
        assert!(workspace.projects[0].articles[ix].document.is_some());
        workspace.archive_article(&content, true, cx);
        let ix = workspace.projects[0].article_ix(&made.id).unwrap();
        let article = &mut workspace.projects[0].articles[ix];
        assert!(article.archived);
        article.unload(cx);
        assert!(article.document.is_none());
        assert!(article.field.is_none());
        workspace.open_article(0, ix, cx);
        cx.global::<Host>().runtime.settle_writes();
        workspace.take_events(cx);
        assert!(
            workspace.projects[0].articles[ix]
                .document
                .as_ref()
                .unwrap()
                .read(cx)
                .source()
                .contains("Durable article text")
        );
    });
}
