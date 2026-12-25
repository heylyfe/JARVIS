mod common;

use common::abs;
use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::palette::{
    CommandId, CommandPalette, PaletteItem, PaletteItemId, PaletteMode, PaletteOutcome,
    COMMAND_DEFINITIONS,
};
use notepad::vault::Date;
use std::sync::Arc;

fn app() -> App {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(abs("/a.txt").as_path(), b"hello");
    fs.put_file_direct(abs("/b.txt").as_path(), b"beta");
    fs.put_file_direct(
        abs("/vault/A.md").as_path(),
        b"# Alpha\n\n[[B]]\n\nbodyneedle",
    );
    fs.put_file_direct(abs("/vault/B.md").as_path(), b"# Beta");
    fs.put_file_direct(
        abs("/vault/Inbox/2024-02-29-clipboard-7-inbox.md").as_path(),
        b"---\ntitle: \"Inbox Note\"\n---\n\nexternalneedle",
    );
    let mut config = Config::for_data_dir(abs("/data"));
    config.default_vault = abs("/vault");
    App::new(fs, config)
}

fn command(palette: &mut CommandPalette, app: &mut App, id: CommandId) -> PaletteItem {
    palette
        .items(app)
        .unwrap()
        .into_iter()
        .find(|item| item.id == PaletteItemId::Command(id))
        .unwrap()
}

#[test]
fn command_filter_and_selection_are_deterministic() {
    let mut app = app();
    let mut palette = CommandPalette::new();
    assert_eq!(
        palette.items(&mut app).unwrap().len(),
        COMMAND_DEFINITIONS.len()
    );
    palette.set_query("graph");
    let items = palette.items(&mut app).unwrap();
    assert!(items
        .iter()
        .any(|item| item.id == PaletteItemId::Command(CommandId::Graph)));
    palette.set_query("syntax");
    assert!(palette
        .items(&mut app)
        .unwrap()
        .iter()
        .any(|item| { item.id == PaletteItemId::Command(CommandId::Settings) }));
    palette.move_selection(1, 3);
    assert_eq!(palette.selected_index(), 1);
    palette.move_selection(-99, 3);
    assert_eq!(palette.selected_index(), 0);
    palette.move_selection(99, 3);
    assert_eq!(palette.selected_index(), 2);
    palette.move_selection(1, 0);
    assert_eq!(palette.selected_index(), 0);
}

#[test]
fn editor_commands_execute_and_recent_opens_the_original_index() {
    let mut app = app();
    let mut palette = CommandPalette::new();
    let item = command(&mut palette, &mut app, CommandId::NewTab);
    assert_eq!(
        palette.execute(&mut app, &item).unwrap(),
        PaletteOutcome::Close
    );
    assert_eq!(app.tabs().len(), 1);

    let id = app.open_file(abs("/a.txt").as_path()).unwrap();
    app.set_caret(id, 0).unwrap();
    app.insert_text(id, "x").unwrap();
    let item = command(&mut palette, &mut app, CommandId::Undo);
    palette.execute(&mut app, &item).unwrap();
    assert_eq!(app.tab_mut(id).unwrap().buffer.text().unwrap(), "hello");
    let item = command(&mut palette, &mut app, CommandId::Redo);
    palette.execute(&mut app, &item).unwrap();
    assert_eq!(app.tab_mut(id).unwrap().buffer.text().unwrap(), "xhello");
    let item = command(&mut palette, &mut app, CommandId::Save);
    palette.execute(&mut app, &item).unwrap();
    assert!(!app.tab(id).unwrap().dirty);
    let item = command(&mut palette, &mut app, CommandId::ToggleWrap);
    palette.execute(&mut app, &item).unwrap();
    assert!(app.tab(id).unwrap().wrap);
    let item = command(&mut palette, &mut app, CommandId::ZoomIn);
    palette.execute(&mut app, &item).unwrap();
    assert!(app.tab(id).unwrap().zoom > 1.0);
    let item = command(&mut palette, &mut app, CommandId::ZoomOut);
    palette.execute(&mut app, &item).unwrap();
    assert!((app.tab(id).unwrap().zoom - 1.0).abs() < 0.0001);
    let item = command(&mut palette, &mut app, CommandId::Settings);
    assert_eq!(
        palette.execute(&mut app, &item).unwrap(),
        PaletteOutcome::OpenSettings
    );

    app.open_file(abs("/b.txt").as_path()).unwrap();
    let item = command(&mut palette, &mut app, CommandId::OpenRecent);
    assert_eq!(
        palette.execute(&mut app, &item).unwrap(),
        PaletteOutcome::ModeChanged
    );
    assert_eq!(palette.mode(), PaletteMode::Recent);
    palette.set_query("a.txt");
    let items = palette.items(&mut app).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, PaletteItemId::Recent(1));
    palette.execute(&mut app, &items[0]).unwrap();
    assert_eq!(
        app.active_tab().unwrap().path.as_deref(),
        Some(abs("/a.txt").as_path())
    );
}

#[test]
fn vault_commands_search_open_notes_daily_note_and_graph() {
    let mut app = app();
    app.open_vault(abs("/vault").as_path()).unwrap();
    let mut palette = CommandPalette::new();
    palette.set_mode(PaletteMode::VaultNotes);
    palette.set_query("Alpha");
    let items = palette.items(&mut app).unwrap();
    assert_eq!(items[0].id, PaletteItemId::VaultNote("A.md".to_string()));
    palette.execute(&mut app, &items[0]).unwrap();
    assert_eq!(
        app.active_tab().unwrap().path.as_deref(),
        Some(abs("/vault/A.md").as_path())
    );

    palette.set_mode(PaletteMode::VaultSearch);
    palette.set_query("externalneedle");
    let items = palette.items(&mut app).unwrap();
    assert_eq!(
        items[0].id,
        PaletteItemId::VaultNote("Inbox/2024-02-29-clipboard-7-inbox.md".to_string())
    );
    palette.execute(&mut app, &items[0]).unwrap();

    palette.set_mode(PaletteMode::Commands);
    let item = command(&mut palette, &mut app, CommandId::DailyNote);
    palette.execute(&mut app, &item).unwrap();
    let daily_path = &abs("/vault/Daily").join(format!("{}.md", Date::today().iso()));
    assert_eq!(
        app.active_tab().unwrap().path.as_deref(),
        Some(daily_path.as_path())
    );
    let item = command(&mut palette, &mut app, CommandId::RebuildIndex);
    palette.execute(&mut app, &item).unwrap();
    let item = command(&mut palette, &mut app, CommandId::Graph);
    assert_eq!(
        palette.execute(&mut app, &item).unwrap(),
        PaletteOutcome::OpenGraph
    );
    let item = command(&mut palette, &mut app, CommandId::QuickSwitch);
    assert_eq!(
        palette.execute(&mut app, &item).unwrap(),
        PaletteOutcome::ModeChanged
    );
    assert_eq!(palette.mode(), PaletteMode::VaultNotes);
    palette.set_mode(PaletteMode::Commands);
    let item = command(&mut palette, &mut app, CommandId::FullTextSearch);
    assert_eq!(
        palette.execute(&mut app, &item).unwrap(),
        PaletteOutcome::ModeChanged
    );
    assert_eq!(palette.mode(), PaletteMode::VaultSearch);
}

#[test]
fn tasks_page_gathers_unticked_boxes_and_opens_the_note_at_the_line() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(
        abs("/vault/Home.md").as_path(),
        b"# Home\r\n\r\n- [ ] Buy rice\r\n- [x] Done\r\n  * [ ] Call Mum\r\n```\r\n- [ ] example\r\n```\r\n> 1. [ ] Quoted\r\n- [ ] \r\n",
    );
    fs.put_file_direct(abs("/vault/Work/Plan.md").as_path(), b"- [ ] Send plan");
    fs.put_file_direct(abs("/vault/.trash/Old.md").as_path(), b"- [ ] Deleted");
    let mut config = Config::for_data_dir(abs("/data"));
    config.default_vault = abs("/vault");
    let mut app = App::new(fs.clone(), config);
    app.open_default_vault().unwrap();
    fs.put_file_direct(abs("/vault/Broken.md").as_path(), b"- [ ] \xff");
    let mut palette = CommandPalette::new();
    let item = command(&mut palette, &mut app, CommandId::Tasks);
    assert_eq!(
        palette.execute(&mut app, &item).unwrap(),
        PaletteOutcome::ModeChanged
    );
    let rows = |palette: &mut CommandPalette, app: &mut App| -> Vec<String> {
        let items = palette.items(app).unwrap();
        items
            .iter()
            .map(|item| format!("{} | {}", item.title, item.subtitle))
            .collect()
    };
    assert_eq!(
        rows(&mut palette, &mut app),
        [
            "Buy rice | Home.md, line 3",
            "Call Mum | Home.md, line 5",
            "Quoted | Home.md, line 9",
            "Send plan | Work/Plan.md, line 1",
        ]
    );
    palette.set_query("mum");
    let items = palette.items(&mut app).unwrap();
    assert_eq!(items.len(), 1);
    palette.execute(&mut app, &items[0]).unwrap();
    let tab = app.active_tab().unwrap();
    assert_eq!(tab.path.as_deref(), Some(abs("/vault/Home.md").as_path()));
    assert_eq!(tab.scroll_line, 4);

    // Not saved yet, but already on the page.
    let id = app.active_tab_id().unwrap();
    app.goto_line(id, 1).unwrap();
    app.insert_text(id, "- [ ] New\n").unwrap();
    palette.set_mode(PaletteMode::Tasks);
    assert_eq!(rows(&mut palette, &mut app)[0], "New | Home.md, line 1");
}
