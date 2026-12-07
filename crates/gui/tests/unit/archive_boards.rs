use super::*;
use artifact::project::{Project as _, fs};
#[gpui::test]
fn archived_boards_keep_their_cards(cx: &mut gpui::TestAppContext) {
    use crate::model::{settings::Settings, state};
    cx.update(|cx| bezel::theme::Theme::install(bezel::theme::Appearance::Light, cx));
    let path = std::env::temp_dir().join(format!("cydonia-archive-board-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    let store = fs::Project::new(&path);
    let mut board = store
        .create_board("Archive", "ARC", artifact::board::View::Lanes)
        .unwrap();
    let column = board.add_column("Todo").id.clone();
    board.add_card(&column, "Preserve this card".into());
    board.archived = true;
    store.save_board(&mut board).unwrap();
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), state::State::default(), cx));
    workspace.update(cx, |workspace, cx| {
        workspace.open_project(path.clone(), cx);
        let project = &workspace.projects[0];
        assert_eq!(project.boards[0].board.read(cx).columns[0].cards.len(), 1);
    });
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn archived_article_releases_its_editor_and_reopens_from_disk(cx: &mut gpui::TestAppContext) {
    use crate::model::{settings::Settings, state};
    cx.update(|cx| bezel::theme::Theme::install(bezel::theme::Appearance::Light, cx));
    let path = std::env::temp_dir().join(format!("cydonia-archive-article-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), state::State::default(), cx));
    let made = fs::Project::new(&path)
        .create_article("Durable article text")
        .unwrap();
    workspace.update(cx, |workspace, cx| {
        workspace.open_project(path.clone(), cx);
        let ix = workspace.projects[0].article_ix(&made.id).unwrap();
        workspace.open_article(0, ix, cx);
        cx.global::<Host>().runtime.settle_writes();
        workspace.run_projects(cx, |_| ());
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
        workspace.run_projects(cx, |_| ());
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
    std::fs::remove_dir_all(path).unwrap();
}
