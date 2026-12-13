use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Constraint;
use ratatui::style::Color;

use super::tabs::EditorTab;
use super::*;
use crate::components::FocusTarget;
use crate::store::manage::overrides::OverrideValue;
use crate::ui::layout::popup_area;

impl OverrideFormComponent {
    fn draft(&self) -> &Draft {
        self.draft.as_ref().expect("open override form")
    }

    fn draft_mut(&mut self) -> &mut Draft {
        self.draft.as_mut().expect("open override form")
    }
}

#[test]
fn failed_override_load_closes_the_form_and_reports_the_error() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let (actions, mut events) = tokio::sync::mpsc::unbounded_channel();
    let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
    let mut form = OverrideFormComponent {
        storage: OverrideStorage::new(directory.path().to_path_buf()),
        ..OverrideFormComponent::new(&ctx)
    };

    let action =
        form.update(ManageAction::OverrideFormRequest(Some("override-missing".into())).into())?;

    assert!(matches!(action, Some(Action::Error(_))));
    assert!(matches!(
        events.try_recv(),
        Ok(Action::Unfocus(FocusTarget::Popup(PopupId::Manage(ManagePopupId::OverrideForm))))
    ));
    assert!(form.draft.is_none());
    Ok(())
}

#[test]
fn form_error_is_rendered_on_the_bottom_border_from_a_list_tab() -> Result<()> {
    let ctx = ComponentContext::test_ctx();
    let mut form = OverrideFormComponent::new(&ctx);
    form.draft = Some(Draft::new(None, yaml_serde::from_str("name: Example")?));
    form.draft_mut().active_tab = EditorTab::Rules;
    form.draft_mut().error = Some(format!("Save failed {}", "测试".repeat(40)));

    let mut terminal = Terminal::new(TestBackend::new(80, 20))?;
    let mut popup = Rect::default();
    terminal.draw(|frame| {
        let area = frame.area();
        popup = popup_area(frame, area, Constraint::Max(100), Constraint::Percentage(90));
        form.draw(frame, area).unwrap();
    })?;
    let buffer = terminal.backend().buffer();
    let error_start = &buffer[(popup.x + 3, popup.bottom() - 1)];
    assert_eq!(error_start.symbol(), "S");
    assert_eq!(error_start.fg, Color::LightRed);
    assert!(
        (popup.x..popup.right()).any(|column| buffer[(column, popup.bottom() - 1)].symbol() == "…")
    );
    Ok(())
}

fn draw_form(form: &mut OverrideFormComponent) -> Result<(Rect, Terminal<TestBackend>)> {
    let mut terminal = Terminal::new(TestBackend::new(80, 20))?;
    let mut popup = Rect::default();
    terminal.draw(|frame| {
        let area = frame.area();
        popup = popup_area(frame, area, Constraint::Max(100), Constraint::Percentage(90));
        form.draw(frame, area).unwrap();
    })?;
    Ok((popup, terminal))
}

#[test]
fn error_summary_covers_the_yaml_scrollbar_on_the_bottom_border() -> Result<()> {
    let ctx = ComponentContext::test_ctx();
    let mut form = OverrideFormComponent::new(&ctx);
    // A long name keeps the YAML tab scrollable sideways.
    form.draft =
        Some(Draft::new(None, yaml_serde::from_str(&format!("name: {}", "x".repeat(200)))?));
    for _ in 0..EditorTab::Yaml.index() {
        form.handle_key_event(KeyCode::Tab.into())?;
    }
    assert!(form.draft().active_tab == EditorTab::Yaml);

    // Without an error the horizontal scrollbar occupies the bottom border and
    // the rounded corners on both sides stay untouched.
    let (popup, terminal) = draw_form(&mut form)?;
    let buffer = terminal.backend().buffer();
    let row = popup.bottom() - 1;
    assert_eq!(buffer[(popup.x + 1, row)].symbol(), "←");
    assert_eq!(buffer[(popup.right() - 2, row)].symbol(), "→");
    assert_eq!(buffer[(popup.x, row)].symbol(), "╰");
    assert_eq!(buffer[(popup.right() - 1, row)].symbol(), "╯");

    // With an error the summary is drawn over it, so no scrollbar remains.
    form.draft_mut().error = Some("Save failed".into());
    let (popup, terminal) = draw_form(&mut form)?;
    let buffer = terminal.backend().buffer();
    let row = popup.bottom() - 1;
    assert!(!(popup.x + 1..popup.right() - 1).any(|column| buffer[(column, row)].symbol() == "←"));
    assert_eq!(buffer[(popup.x + 3, row)].symbol(), "S");
    assert_eq!(buffer[(popup.x + 3, row)].fg, Color::LightRed);
    Ok(())
}

#[test]
fn list_edit_and_save_failures_remain_in_the_form() -> Result<()> {
    let ctx = ComponentContext::test_ctx();
    let mut form = OverrideFormComponent::new(&ctx);
    form.draft = Some(Draft::new(None, yaml_serde::from_str("name: Example")?));
    form.handle_key_event(KeyCode::Tab.into())?;

    let Some(edit @ Action::SpawnExternalEditor { .. }) =
        form.handle_key_event(KeyCode::Char('a').into())?
    else {
        panic!("expected a rule editor");
    };
    let Action::SpawnExternalEditor { filepath, .. } = &edit else { unreachable!() };
    let path = filepath.clone();
    let invalid = "[an, invalid, rule]";
    std::fs::write(&path, invalid)?;
    let revert = Shortcut::key_label("r", "shortcuts.revert");
    assert!(matches!(form.update(edit)?, Some(Action::RefreshShortcuts)));
    assert!(form.shortcuts().contains(&revert));
    assert!(form.draft().error.as_ref().is_some_and(|message| message.contains("sequence")));
    form.handle_key_event(KeyCode::Tab.into())?;
    form.handle_key_event(KeyCode::Enter.into())?;
    assert!(form.draft().active_tab == EditorTab::Rules);
    assert!(form.draft().pending_save.is_none());

    let Some(retry @ Action::SpawnExternalEditor { .. }) =
        form.handle_key_event(KeyCode::Char('e').into())?
    else {
        panic!("expected to reopen the rejected rule");
    };
    let Action::SpawnExternalEditor { filepath, .. } = &retry else { unreachable!() };
    assert_eq!(filepath, &path);
    assert_eq!(std::fs::read_to_string(&path)?, invalid);
    std::fs::write(&path, "MATCH,DIRECT")?;
    form.update(retry)?;
    assert!(form.draft().error.is_none());
    assert!(!path.exists());
    assert_eq!(form.draft().metadata.rules.prepend, ["MATCH,DIRECT"]);

    let Some(edit @ Action::SpawnExternalEditor { .. }) =
        form.handle_key_event(KeyCode::Char('e').into())?
    else {
        panic!("expected to edit the saved rule");
    };
    let Action::SpawnExternalEditor { filepath, .. } = &edit else { unreachable!() };
    let path = filepath.clone();
    std::fs::write(&path, invalid)?;
    form.update(edit)?;
    form.handle_key_event(KeyCode::Char('r').into())?;
    assert!(form.draft().error.is_none());
    assert!(!path.exists());
    assert_eq!(form.draft().metadata.rules.prepend, ["MATCH,DIRECT"]);

    let (sender, receiver) = oneshot::channel();
    form.draft_mut().pending_save = Some(receiver);
    assert!(sender.send(Err(anyhow::anyhow!("Permission denied"))).is_ok());
    assert!(matches!(form.update(Action::Tick)?, Some(Action::RefreshShortcuts)));
    assert!(
        form.draft().error.as_ref().is_some_and(|message| message.contains("Permission denied"))
    );
    assert!(form.draft().pending_save.is_none());
    Ok(())
}

#[test]
fn fields_keep_invalid_input_focused_until_it_is_fixed() -> Result<()> {
    let ctx = ComponentContext::test_ctx();
    let mut form = OverrideFormComponent::new(&ctx);
    form.update(ManageAction::OverrideFormRequest(None).into())?;
    for key in [KeyCode::Down, KeyCode::Tab, KeyCode::BackTab, KeyCode::Enter] {
        assert!(form.handle_key_event(key.into())?.is_none());
        assert!(form.draft().active_tab == EditorTab::Fields);
        assert!(form.draft().pending_save.is_none());
    }

    assert!(form.handle_key_event(KeyCode::Char('X').into())?.is_none());
    let toggle = Shortcut::key_label("Space", "shortcuts.toggle");
    assert!(matches!(form.handle_key_event(KeyCode::Down.into())?, Some(Action::RefreshShortcuts)));
    assert!(form.shortcuts().contains(&toggle));
    assert!(matches!(form.handle_key_event(KeyCode::Down.into())?, Some(Action::RefreshShortcuts)));
    assert!(!form.shortcuts().contains(&toggle));
    for digit in "70000".chars() {
        form.handle_key_event(KeyCode::Char(digit).into())?;
    }
    for key in [KeyCode::Up, KeyCode::Down, KeyCode::Tab, KeyCode::BackTab, KeyCode::Enter] {
        assert!(form.handle_key_event(key.into())?.is_none());
        assert!(form.draft().active_tab == EditorTab::Fields);
        assert!(form.draft().pending_save.is_none());
    }
    let mut terminal = Terminal::new(TestBackend::new(100, 10))?;
    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(14, 4)].symbol(), "7");
    assert_eq!(buffer[(14, 4)].fg, Color::LightRed);

    for _ in 0..5 {
        form.handle_key_event(KeyCode::Backspace.into())?;
    }
    assert_eq!(form.draft().metadata.overrides.mixed_port, OverrideValue::Inherit);
    for digit in "65535".chars() {
        form.handle_key_event(KeyCode::Char(digit).into())?;
    }
    assert_eq!(form.draft().metadata.overrides.mixed_port, OverrideValue::Value("65535".parse()?));
    form.handle_key_event(KeyCode::Tab.into())?;
    assert!(form.draft().active_tab == EditorTab::Rules);
    Ok(())
}

#[test]
fn rejected_yaml_can_be_reopened_and_blocks_switching_or_saving() -> Result<()> {
    let (actions, _events) = tokio::sync::mpsc::unbounded_channel();
    let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
    let mut form = OverrideFormComponent::new(&ctx);
    form.draft = Some(Draft::new(
        None,
        yaml_serde::from_str("name: Before\noverrides: {mixed-port: 7890}")?,
    ));
    form.handle_key_event(KeyCode::Home.into())?;
    form.handle_key_event(KeyCode::BackTab.into())?;
    let Some(mut edit @ Action::SpawnExternalEditor { .. }) =
        form.handle_key_event(KeyCode::Char('e').into())?
    else {
        panic!("expected an external YAML editor");
    };
    let Action::SpawnExternalEditor { filepath, .. } = &edit else { unreachable!() };
    let path = filepath.clone();

    for invalid in [
        "overrides: {}",
        "name: ''",
        "name: After\noverrides: {mixed-port: 0}",
        "name: After\noverrides: {mixed-port: 70000}",
        "name: After\noverrides: {mixed-port: '7890'}",
    ] {
        std::fs::write(&path, invalid)?;
        assert!(matches!(form.update(edit)?, Some(Action::RefreshShortcuts)));
        let error = form.draft().error.clone();
        assert!(error.as_ref().is_some_and(|error| !error.is_empty()));
        assert_eq!(form.draft().metadata.name, "Before");
        assert_eq!(std::fs::read_to_string(&path)?, invalid);
        for key in [KeyCode::Tab, KeyCode::BackTab, KeyCode::Enter] {
            form.handle_key_event(key.into())?;
            assert!(form.draft().active_tab == EditorTab::Yaml);
            assert!(form.draft().pending_save.is_none());
            assert_eq!(form.draft().error, error);
        }
        let Some(reopened @ Action::SpawnExternalEditor { .. }) =
            form.handle_key_event(KeyCode::Char('e').into())?
        else {
            panic!("expected the rejected YAML to be editable again");
        };
        assert!(
            matches!(&reopened, Action::SpawnExternalEditor { filepath, .. } if filepath == &path)
        );
        edit = reopened;
    }

    std::fs::write(&path, "name: After\noverrides: {mixed-port: null}")?;
    assert!(matches!(form.update(edit)?, Some(Action::RefreshShortcuts)));
    assert!(form.draft().error.is_none());
    assert!(!path.exists());
    let mut terminal = Terminal::new(TestBackend::new(60, 10))?;
    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    let preview = (0..11).map(|x| terminal.backend().buffer()[(x, 1)].symbol()).collect::<String>();
    assert_eq!(preview, "name: After");
    form.handle_key_event(KeyCode::Tab.into())?;
    assert!(form.draft().active_tab == EditorTab::Fields);
    form.handle_key_event(KeyCode::Char('!').into())?;
    form.handle_key_event(KeyCode::Down.into())?;
    form.handle_key_event(KeyCode::Down.into())?;
    let metadata = &form.draft().metadata;
    assert_eq!(metadata.name, "After!");
    assert_eq!(metadata.overrides.mixed_port, OverrideValue::Null);
    form.handle_key_event(KeyCode::BackTab.into())?;
    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    let preview = (0..12).map(|x| terminal.backend().buffer()[(x, 1)].symbol()).collect::<String>();
    assert_eq!(preview, "name: After!");
    Ok(())
}

#[test]
fn rejected_yaml_is_previewed_until_reverted() -> Result<()> {
    let ctx = ComponentContext::test_ctx();
    let mut form = OverrideFormComponent::new(&ctx);
    form.draft = Some(Draft::new(
        None,
        yaml_serde::from_str("name: Before\noverrides: {mixed-port: 7890}")?,
    ));
    form.handle_key_event(KeyCode::BackTab.into())?;
    let Some(edit @ Action::SpawnExternalEditor { .. }) =
        form.handle_key_event(KeyCode::Char('e').into())?
    else {
        panic!("expected an external YAML editor");
    };
    let Action::SpawnExternalEditor { filepath, .. } = &edit else { unreachable!() };
    let path = filepath.clone();
    let rejected = "overrides: {mixed-port: 0}";
    std::fs::write(&path, rejected)?;

    let revert = Shortcut::key_label("r", "shortcuts.revert");
    assert!(matches!(form.update(edit)?, Some(Action::RefreshShortcuts)));
    assert!(form.shortcuts().contains(&revert));
    assert!(form.draft().error.is_some());
    assert_eq!(form.draft().metadata.name, "Before");
    let mut terminal = Terminal::new(TestBackend::new(60, 10))?;
    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    let preview = (0..rejected.len() as u16)
        .map(|x| terminal.backend().buffer()[(x, 1)].symbol())
        .collect::<String>();
    assert_eq!(preview, rejected);

    form.draft_mut().active_tab = EditorTab::Rules;
    form.handle_key_event(KeyCode::Enter.into())?;
    assert!(form.draft().active_tab == EditorTab::Yaml);
    assert!(form.draft().pending_save.is_none());

    assert!(matches!(
        form.handle_key_event(KeyCode::Char('r').into())?,
        Some(Action::RefreshShortcuts)
    ));
    assert!(!form.shortcuts().contains(&revert));
    assert!(form.draft().error.is_none());
    assert!(!path.exists());
    assert!(form.draft().active_tab == EditorTab::Yaml);
    assert_eq!(form.draft().metadata.overrides.mixed_port, OverrideValue::Value("7890".parse()?));
    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    let preview = (0..12).map(|x| terminal.backend().buffer()[(x, 1)].symbol()).collect::<String>();
    assert_eq!(preview, "name: Before");
    form.handle_key_event(KeyCode::Tab.into())?;
    assert!(form.draft().active_tab == EditorTab::Fields);
    Ok(())
}

#[test]
fn applying_yaml_refreshes_cached_list_items() -> Result<()> {
    let ctx = ComponentContext::test_ctx();
    let mut form = OverrideFormComponent::new(&ctx);
    form.draft =
        Some(Draft::new(None, yaml_serde::from_str("name: Example\nrules: {prepend: [Old]}")?));
    form.handle_key_event(KeyCode::Tab.into())?;
    let mut terminal = Terminal::new(TestBackend::new(60, 10))?;
    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    assert_eq!(terminal.backend().buffer()[(2, 2)].symbol(), "O");

    form.handle_key_event(KeyCode::BackTab.into())?;
    form.handle_key_event(KeyCode::BackTab.into())?;
    let Some(edit @ Action::SpawnExternalEditor { .. }) =
        form.handle_key_event(KeyCode::Char('e').into())?
    else {
        panic!("expected an external YAML editor");
    };
    let Action::SpawnExternalEditor { filepath, .. } = &edit else { unreachable!() };
    std::fs::write(filepath, "name: Example\nrules: {prepend: [New]}")?;
    form.update(edit)?;
    form.handle_key_event(KeyCode::Tab.into())?;
    form.handle_key_event(KeyCode::Tab.into())?;

    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    assert_eq!(terminal.backend().buffer()[(2, 2)].symbol(), "N");
    Ok(())
}

async fn finish_save(form: &mut OverrideFormComponent) -> Result<Option<Action>> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(action) = form.update(Action::Tick)? {
                return Ok(Some(action));
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await?
}

#[tokio::test]
async fn create_and_rename_share_the_form_and_save_the_config_with_the_name() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let (actions, mut events) = tokio::sync::mpsc::unbounded_channel();
    let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
    let mut form = OverrideFormComponent {
        storage: OverrideStorage::new(directory.path().to_path_buf()),
        ..OverrideFormComponent::new(&ctx)
    };
    form.update(ManageAction::OverrideFormRequest(None).into())?;
    form.handle_key_event(KeyCode::Enter.into())?;
    assert!(form.draft().pending_save.is_none());
    for digit in "1234567".chars() {
        form.handle_key_event(KeyCode::Char(digit).into())?;
    }

    let mut terminal = Terminal::new(TestBackend::new(40, 8))?;
    terminal.draw(|frame| form.draft_mut().draw_editor(frame, frame.area()))?;
    let divider = &terminal.backend().buffer()[(0, 2)];
    assert_eq!(divider.symbol(), "─");
    assert_eq!(divider.fg, Color::DarkGray);

    form.handle_key_event(KeyCode::Down.into())?;
    form.handle_key_event(KeyCode::Char(' ').into())?;
    form.handle_key_event(KeyCode::Char(' ').into())?;
    assert_eq!(form.draft().metadata.overrides.allow_lan, OverrideValue::Value(false));
    form.handle_key_event(KeyCode::Char(' ').into())?;
    assert_eq!(form.draft().metadata.overrides.allow_lan, OverrideValue::Inherit);
    form.handle_key_event(KeyCode::Char(' ').into())?;
    assert!(form.storage.scan()?.entries.is_empty());
    form.handle_key_event(KeyCode::Enter.into())?;
    assert!(matches!(
        finish_save(&mut form).await?,
        Some(Action::Unfocus(FocusTarget::Popup(PopupId::Manage(ManagePopupId::OverrideForm))))
    ));
    let Action::Manage(ManageAction::OverrideSaved(id)) = events.try_recv()? else {
        panic!("the form should report the new override ID");
    };
    let entries = form.storage.scan()?.entries;
    assert_eq!(entries[0].id, id);
    assert_eq!(entries[0].metadata.name, "1234567");
    assert_eq!(entries[0].metadata.overrides.allow_lan, OverrideValue::Value(true));

    form.update(ManageAction::OverrideFormRequest(Some(id.clone())).into())?;
    form.handle_key_event(KeyCode::Up.into())?;
    form.handle_key_event(KeyCode::Char('8').into())?;
    form.handle_key_event(KeyCode::Enter.into())?;
    assert!(matches!(
        finish_save(&mut form).await?,
        Some(Action::Unfocus(FocusTarget::Popup(PopupId::Manage(ManagePopupId::OverrideForm))))
    ));
    assert!(
        matches!(events.try_recv()?, Action::Manage(ManageAction::OverrideSaved(saved)) if saved == id)
    );
    let entries = form.storage.scan()?.entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].metadata.name, "12345678");
    assert_eq!(entries[0].metadata.overrides.allow_lan, OverrideValue::Value(true));
    Ok(())
}
