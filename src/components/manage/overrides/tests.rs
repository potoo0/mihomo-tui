use std::time::Duration;

use crossterm::event::KeyCode;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use rust_i18n::t;

use super::*;
use crate::app::message::MsgBoxBody;
use crate::store::manage::overrides::OverrideMetadata;

fn render(component: &mut OverrideComponent) -> Result<()> {
    let mut terminal = Terminal::new(TestBackend::new(80, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    Ok(())
}

fn overrides_component(count: usize) -> Result<(tempfile::TempDir, OverrideComponent)> {
    let directory = tempfile::tempdir()?;
    let mut component = OverrideComponent {
        override_storage: OverrideStorage::new(directory.path().to_path_buf()),
        profile_storage: ProfileStorage::new(directory.path().to_path_buf()),
        ..OverrideComponent::new(&ComponentContext::test_ctx())
    };
    for index in 0..count {
        component.override_storage.create(&OverrideMetadata {
            name: format!("Override {index}"),
            ..Default::default()
        })?;
    }
    component.start()?;
    Ok((directory, component))
}

#[test]
fn list_scrolls_pages_and_keeps_the_selection_visible() -> Result<()> {
    let (_directory, mut component) = overrides_component(30)?;
    render(&mut component)?;
    let last_name = component.entries.last().map(|entry| entry.name.clone()).unwrap();
    component.handle_key_event(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT))?;
    assert_eq!(
        component.selected_entry().map(|entry| entry.name.as_str()),
        Some(last_name.as_str())
    );
    render(&mut component)?;
    assert!(
        (component.navigator.scroller.pos()..component.navigator.scroller.end_pos()).contains(&29)
    );

    component.handle_key_event(KeyCode::PageUp.into())?;
    let focused = component.navigator.focused.unwrap();
    assert_eq!(focused, 29 - component.navigator.scroller.viewport_content_length());
    render(&mut component)?;
    assert!(
        (component.navigator.scroller.pos()..component.navigator.scroller.end_pos())
            .contains(&focused)
    );
    Ok(())
}

#[test]
fn scrollbar_replaces_the_divider_instead_of_covering_the_list() -> Result<()> {
    let (_directory, mut component) = overrides_component(30)?;
    let mut terminal = Terminal::new(TestBackend::new(80, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    // Percentage(40) of 80 columns: the list is 32 wide and the divider is x=32.
    assert_eq!(buffer[(32, 0)].symbol(), "↑");
    assert_eq!(buffer[(32, 11)].symbol(), "↓");
    assert_eq!(buffer[(31, 0)].symbol(), " ");

    let (_directory, mut short) = overrides_component(2)?;
    let mut terminal = Terminal::new(TestBackend::new(80, 12))?;
    terminal.draw(|frame| short.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    // Not scrollable: the plain divider stays and no scrollbar is drawn.
    assert_eq!(buffer[(32, 0)].symbol(), "│");
    Ok(())
}

#[test]
fn delete_asks_for_confirmation_through_a_message_box() -> Result<()> {
    let (_directory, mut component) = overrides_component(1)?;
    let name = component.entries[0].name.clone();
    render(&mut component)?;

    let Some(Action::MsgBox(request)) = component.handle_key_event(KeyCode::Char('d').into())?
    else {
        panic!("expected a confirmation");
    };
    assert_eq!(request.title, "titles.override_delete");
    let MsgBoxBody::Lines(lines) = request.body else {
        panic!("expected styled lines");
    };
    assert!(lines[0].to_string().contains(&name));
    assert!(request.approve.is_some());
    // Nothing happens until the message box is answered on a later tick.
    assert!(component.delete.is_busy());
    assert!(!component.delete.is_deleting());
    Ok(())
}

#[tokio::test]
async fn confirmed_delete_removes_the_override_and_dismissal_keeps_it() -> Result<()> {
    let (_directory, mut component) = overrides_component(2)?;
    let second = component.entries[1].id.clone();
    render(&mut component)?;
    component.handle_key_event(KeyCode::Down.into())?;
    assert_eq!(component.selected_id(), Some(second.as_str()));

    // Dismissing the message box drops the approval sender, so nothing is deleted.
    let Some(Action::MsgBox(request)) = component.handle_key_event(KeyCode::Char('d').into())?
    else {
        panic!("expected a confirmation");
    };
    drop(request);
    assert!(component.update(Action::Tick)?.is_none());
    assert!(!component.delete.is_busy());
    assert!(component.override_storage.load(&second).is_ok());

    // Confirming runs the deletion in the background; ticks collect the result.
    let Some(Action::MsgBox(mut request)) =
        component.handle_key_event(KeyCode::Char('d').into())?
    else {
        panic!("expected a confirmation");
    };
    request.approve.take().unwrap().send(()).await?;
    let completed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(action) = component.update(Action::Tick)? {
                return Ok::<_, anyhow::Error>(action);
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await??;
    assert!(matches!(completed, Action::RefreshShortcuts));
    assert!(!component.delete.is_busy());
    assert!(component.override_storage.load(&second).is_err());
    assert_eq!(component.entries.len(), 1);
    Ok(())
}

#[test]
fn selection_follows_the_id_and_falls_back_to_the_previous_position() -> Result<()> {
    let (_directory, mut component) = overrides_component(3)?;
    render(&mut component)?;
    component.handle_key_event(KeyCode::Down.into())?;
    let selected = component.selected_id().unwrap().to_owned();
    let inserted = component
        .override_storage
        .create(&OverrideMetadata { name: "Before".into(), ..Default::default() })?;
    component.activate()?;
    assert_eq!(component.navigator.focused, Some(2));
    assert_eq!(component.selected_id(), Some(selected.as_str()));
    component.override_storage.delete(&selected)?;
    component.activate()?;
    assert_eq!(component.navigator.focused, Some(2));
    assert_eq!(component.selected_entry().unwrap().name, "Override 2");
    component.update(ManageAction::OverrideSaved(inserted.clone()).into())?;
    assert_eq!(component.selected_id(), Some(inserted.as_str()));
    Ok(())
}

#[test]
fn partial_profile_scan_keeps_known_users_and_marks_unknown_usage() -> Result<()> {
    use crate::store::manage::profile::{ProfileMetadata, ProfileSource, SourceSnapshot};

    let (directory, mut component) = overrides_component(2)?;
    let id = component.entries[0].id.clone();
    for name in ["Beta", "Alpha"] {
        component.profile_storage.create(
            &ProfileMetadata {
                name: name.into(),
                source: ProfileSource::File { path: directory.path().join("source.yaml") },
                overrides: vec![id.clone(), id.clone()],
            },
            &SourceSnapshot::try_from(b"mode: rule\n".to_vec())?,
        )?;
    }
    std::fs::create_dir(directory.path().join("profiles/broken"))?;
    component.activate()?;
    assert!(component.scan_warning.is_some());
    assert_eq!(component.users_of(&id), ["Alpha", "Beta"]);
    assert!(matches!(
        component.handle_key_event(KeyCode::Char('d').into())?,
        Some(Action::Error(_))
    ));
    let other = component.entries[1].id.clone();
    component.update(ManageAction::OverrideSaved(other).into())?;
    let mut terminal = Terminal::new(TestBackend::new(100, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    let screen: String =
        terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(screen.contains(t!("status.unknown").as_ref()));
    assert!(!screen.contains(t!("ui.none").as_ref()));
    Ok(())
}

#[test]
fn details_show_the_storage_path_below_the_name() -> Result<()> {
    let (directory, mut component) = overrides_component(1)?;
    let expected = directory
        .path()
        .join("overrides")
        .join(format!("{}.yaml", component.selected_entry().unwrap().id));
    let mut terminal = Terminal::new(TestBackend::new(240, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    let row: String = (0..240).map(|x| buffer[(x, 1)].symbol()).collect();
    assert!(row.contains(&format!("Path: {}", expected.display())), "{row}");
    Ok(())
}

#[test]
fn unreadable_profile_directory_leaves_override_usage_unknown() -> Result<()> {
    let (directory, mut component) = overrides_component(1)?;
    std::fs::write(directory.path().join("profiles"), "")?;
    component.activate()?;
    let failure = t!("ui.scan_failed", item = t!("tabs.profiles"), error = "");
    assert!(component.scan_warning.as_deref().unwrap().starts_with(failure.as_ref()));
    assert!(component.bindings_incomplete);
    Ok(())
}

#[test]
fn scan_warnings_identify_both_sources_on_the_overrides_tab() -> Result<()> {
    let (directory, mut component) = overrides_component(1)?;
    std::fs::write(directory.path().join("profiles"), "")?;
    for id in ["override-broken", "override-invalid"] {
        std::fs::write(directory.path().join(format!("overrides/{id}.yaml")), "name: [")?;
    }

    component.activate()?;
    let warning = component.scan_warning.as_deref().unwrap();
    let (profiles, overrides) = warning.split_once('\n').unwrap();
    assert!(profiles.starts_with("Could not load Profiles · "), "{warning}");
    assert!(overrides.starts_with("Could not load Overrides (2) · "), "{warning}");
    let mut terminal = Terminal::new(TestBackend::new(240, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(0, 10)].symbol(), "⚠");
    assert_eq!(buffer[(0, 11)].symbol(), "⚠");
    Ok(())
}
