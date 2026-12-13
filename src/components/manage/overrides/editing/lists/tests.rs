use std::io::Write;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use tempfile::NamedTempFile;

use super::editor::{ExternalEdit, position_on_blank_line};
use super::*;

#[test]
fn only_vim_and_neovim_open_on_the_blank_line() {
    for editor in ["vim", "/usr/bin/nvim", "vi", "nano"] {
        let mut args = vec!["-n".to_owned(), "--".to_owned()];
        position_on_blank_line(editor, &mut args);
        if matches!(editor, "vi" | "nano") {
            assert_eq!(args, ["-n", "--"]);
        } else {
            assert_eq!(args, ["-n", "+", "--"]);
        }
    }
}

#[test]
fn bucket_navigation_follows_variant_order_and_stops_at_the_ends() {
    assert_eq!(ListEditor::default().bucket, Bucket::Prepend);
    assert_eq!(Bucket::Append.step(-1), Bucket::Prepend);
    assert_eq!(Bucket::Prepend.step(-1), Bucket::Prepend);
    assert_eq!(Bucket::Prepend.step(1), Bucket::Append);
    assert_eq!(Bucket::Append.step(1), Bucket::Delete);
    assert_eq!(Bucket::Delete.step(1), Bucket::Delete);
    assert_eq!(Bucket::Delete.step(-1), Bucket::Append);
}

#[test]
fn list_labels_reuse_the_bucket_cache_until_entries_change() {
    let mut editor = ListEditor::default();
    let mut items = vec!["First", "Second"];
    let prepend = Bucket::Prepend as usize;
    let append = Bucket::Append as usize;
    assert_eq!(
        ListEditor::entry_labels(&mut editor.entry_labels[prepend], &items),
        ["First", "Second"]
    );
    editor.handle_key(&mut items, "", KeyCode::Down.into());
    assert!(editor.entry_labels[prepend].is_some());

    editor.handle_key(&mut items, "", KeyCode::Right.into());
    assert_eq!(ListEditor::entry_labels(&mut editor.entry_labels[append], &["Append"]), ["Append"]);
    editor.handle_key(&mut items, "", KeyCode::Left.into());
    assert_eq!(
        ListEditor::entry_labels(&mut editor.entry_labels[prepend], &[] as &[&str]),
        ["First", "Second"]
    );

    editor.handle_key(&mut items, "", KeyEvent::new(KeyCode::Down, KeyModifiers::CONTROL));
    assert_eq!(
        ListEditor::entry_labels(&mut editor.entry_labels[prepend], &items),
        ["Second", "First"]
    );
    editor.handle_key(&mut items, "", KeyCode::Char('d').into());
    assert_eq!(ListEditor::entry_labels(&mut editor.entry_labels[prepend], &items), ["Second"]);
    assert!(editor.entry_labels[append].is_some());
}

#[test]
fn reorder_after_yaml_shortens_the_list_works_before_redraw() -> Result<()> {
    let mut metadata: OverrideMetadata =
        yaml_serde::from_str("name: Example\nrules: {prepend: [First, Second, Third]}")?;
    let mut tab = ListTab::rules();
    tab.editor.navigator.focused = Some(2);

    metadata.rules.prepend.remove(0);
    tab.reload(&metadata);
    let mut error = None;
    let move_up = KeyEvent::new(KeyCode::Up, KeyModifiers::CONTROL);
    tab.handle_key(TabContext::new(&mut metadata, &mut error), move_up)?;

    assert_eq!(metadata.rules.prepend, ["Third", "Second"]);
    assert_eq!(tab.editor.navigator.focused, Some(0));

    metadata.rules.prepend.clear();
    tab.reload(&metadata);
    tab.handle_key(TabContext::new(&mut metadata, &mut error), move_up)?;
    assert!(metadata.rules.prepend.is_empty());
    Ok(())
}

#[test]
fn proxy_editor_accepts_objects_for_append_and_names_for_delete() -> Result<()> {
    let mut metadata = yaml_serde::from_str("name: Example")?;
    let mut view = ListTab::proxies();

    for (bucket, input, accepted) in [
        (Bucket::Append, "{name: New, type: direct}", true),
        (Bucket::Append, "# Enter one proxy as a YAML object.", false),
        (Bucket::Delete, "{name: 10}", false),
        (Bucket::Delete, "Old", true),
        (Bucket::Delete, "10", true),
        (Bucket::Delete, "true", true),
        (Bucket::Delete, "null", true),
    ] {
        let mut file = NamedTempFile::new()?;
        file.write_all(input.as_bytes())?;
        let path = file.path().to_owned();
        view.editor.external_file = Some(ExternalEdit { file, bucket, index: None, preview: None });
        view.editor.entry_labels[bucket as usize] = Some(vec!["Cached".to_owned()]);
        let mut error = Some("Previous edit error".to_owned());
        let context = TabContext::new(&mut metadata, &mut error);
        assert_eq!(view.finish_external_editor(&path, context).is_ok(), accepted);
        assert_eq!(error.is_none(), accepted);
        assert_eq!(view.editor.entry_labels[bucket as usize].is_none(), accepted);
    }

    assert_eq!(metadata.proxies.append[0]["name"].as_str(), Some("New"));
    assert_eq!(metadata.proxies.delete, ["Old", "10", "true", "null"]);
    Ok(())
}

#[test]
fn rejected_proxy_draft_is_visible_without_changing_the_list() -> Result<()> {
    let mut metadata =
        yaml_serde::from_str("name: Example\nproxies: {prepend: [{name: First}, {name: Second}]}")?;
    let mut tab = ListTab::proxies();
    let mut terminal = Terminal::new(TestBackend::new(60, 3))?;
    let mut error = None;

    for (key, draft_row) in [('a', 2), ('e', 1)] {
        let TabKeyOutcome::Action(Action::SpawnExternalEditor { filepath, .. }) =
            tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::Char(key).into())?
        else {
            panic!("expected a proxy editor");
        };
        std::fs::write(&filepath, "invalid proxy")?;
        assert!(
            tab.finish_external_editor(&filepath, TabContext::new(&mut metadata, &mut error))
                .is_err()
        );

        terminal.draw(|frame| tab.draw(frame, frame.area(), &metadata))?;
        let buffer = terminal.backend().buffer();
        let preview = (0..15).map(|x| buffer[(x, draft_row)].symbol()).collect::<String>();
        assert_eq!(preview, "⚠ invalid proxy");
        assert_eq!(buffer[(0, draft_row)].fg, Color::LightRed);
        let header = (0..60).map(|x| buffer[(x, 0)].symbol()).collect::<String>();
        assert!(header.contains("(2)"));
        assert_eq!(metadata.proxies.prepend[0]["name"].as_str(), Some("First"));

        tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::Char('r').into())?;
        terminal.draw(|frame| tab.draw(frame, frame.area(), &metadata))?;
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 1)].symbol(), "›");
        assert_eq!(buffer[(8, 1)].symbol(), "F");
        assert_eq!(buffer[(0, 2)].symbol(), "-");
    }
    Ok(())
}

#[test]
fn list_scrolls_pages_and_keeps_the_selection_visible() -> Result<()> {
    let mut metadata = OverrideMetadata {
        name: "Example".into(),
        rules: OverrideList {
            prepend: (0..30).map(|index| format!("rule-{index}")).collect(),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut tab = ListTab::rules();
    let mut terminal = Terminal::new(TestBackend::new(60, 6))?;
    let mut error = None;
    terminal.draw(|frame| tab.draw(frame, frame.area(), &metadata))?;

    tab.handle_key(
        TabContext::new(&mut metadata, &mut error),
        KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
    )?;
    assert_eq!(tab.editor.navigator.focused, Some(29));
    terminal.draw(|frame| tab.draw(frame, frame.area(), &metadata))?;
    let scroller = &tab.editor.navigator.scroller;
    assert!((scroller.pos()..scroller.end_pos()).contains(&29));

    tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::PageUp.into())?;
    let focused = tab.editor.navigator.focused.unwrap();
    let scroller = &tab.editor.navigator.scroller;
    assert_eq!(focused, 29 - scroller.viewport_content_length());
    terminal.draw(|frame| tab.draw(frame, frame.area(), &metadata))?;
    let scroller = &tab.editor.navigator.scroller;
    assert!((scroller.pos()..scroller.end_pos()).contains(&focused));

    // Moving back up must keep the highlight and the `›` marker in the same row.
    tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::Up.into())?;
    terminal.draw(|frame| tab.draw(frame, frame.area(), &metadata))?;
    let buffer = terminal.backend().buffer();
    let focused = tab.editor.navigator.focused.unwrap() - tab.editor.navigator.scroller.pos();
    assert_eq!(buffer[(0, focused as u16 + 1)].symbol(), "›");
    assert_eq!(buffer[(0, focused as u16 + 1)].fg, Color::LightCyan);
    // The scrollbar replaces the popup's right border.
    assert_eq!(buffer[(59, 1)].symbol(), "↑");
    Ok(())
}

#[test]
fn new_entries_use_the_template_for_the_selected_bucket() -> Result<()> {
    let mut tab = ListTab::rules();
    let mut metadata = OverrideMetadata::default();
    let mut error = None;
    for (bucket, key) in [
        (Bucket::Prepend, "overrides.editor.rule_add_template"),
        (Bucket::Append, "overrides.editor.rule_add_template"),
        (Bucket::Delete, "overrides.editor.rule_delete_template"),
    ] {
        tab.editor.bucket = bucket;
        let context = TabContext::new(&mut metadata, &mut error);
        let TabKeyOutcome::Action(Action::SpawnExternalEditor { filepath, .. }) =
            tab.handle_key(context, KeyCode::Char('a').into())?
        else {
            panic!("expected an external editor");
        };
        assert_eq!(std::fs::read_to_string(filepath)?, format!("{}\n\n", rust_i18n::t!(key)));
        let context = TabContext::new(&mut metadata, &mut error);
        tab.handle_key(context, KeyCode::Char('r').into())?;
    }
    Ok(())
}

#[test]
fn bucket_titles_follow_the_editor_language() {
    for (bucket, en, zh) in [
        (Bucket::Prepend, "Prepend", "前置"),
        (Bucket::Append, "Append", "追加"),
        (Bucket::Delete, "Delete", "删除"),
    ] {
        assert_eq!(rust_i18n::t!(bucket.title_key(), locale = "en"), en);
        assert_eq!(rust_i18n::t!(bucket.title_key(), locale = "zh-CN"), zh);
    }
}
