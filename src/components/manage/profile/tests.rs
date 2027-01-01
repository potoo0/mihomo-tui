use std::sync::Arc;
use std::time::Duration;

use crossterm::event::KeyCode;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;
use crate::config::ManageConfig;
use crate::mihomo::{DirectConfig, MihomoPaths};
use crate::store::manage::applied::{AppliedRecord, AppliedStorage};
use crate::store::manage::overrides::OverrideMetadata;
use crate::store::manage::profile::SourceSnapshot;
use crate::ui::layout::ellipsize;
use crate::utils::sha256;

fn render(component: &mut ProfileComponent) -> Result<()> {
    let mut terminal = Terminal::new(TestBackend::new(80, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    Ok(())
}

fn profiles_component(count: usize) -> Result<ProfileComponent> {
    let data = tempfile::tempdir()?;
    profiles_in(&data, count)
}

fn profiles_in(data: &tempfile::TempDir, count: usize) -> Result<ProfileComponent> {
    let storage = ProfileStorage::new(data.path().to_path_buf());
    let snapshot = SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?;
    for index in 0..count {
        storage.create(
            &ProfileMetadata {
                name: format!("Profile {index}"),
                source: ProfileSource::Url { url: "https://example.com/config".into() },
                overrides: Vec::new(),
            },
            &snapshot,
        )?;
    }
    let mut component = ProfileComponent::with_storage(&ComponentContext::test_ctx(), storage);
    component.start()?;
    Ok(component)
}

#[test]
fn activation_tracks_the_profile_across_reordering_and_falls_back_to_its_position() -> Result<()> {
    let data = tempfile::tempdir()?;
    let mut component = profiles_in(&data, 3)?;
    assert_eq!(component.navigator.focused, Some(0));
    render(&mut component)?;
    component.handle_key_event(KeyCode::Down.into())?;
    let selected = component.selected_profile().unwrap().id.clone();
    let storage = component.profile_storage.clone();
    let snapshot = SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?;
    let inserted = storage.create(
        &ProfileMetadata {
            name: "Before".into(),
            source: ProfileSource::File { path: data.path().join("input.yaml") },
            overrides: Vec::new(),
        },
        &snapshot,
    )?;
    component.activate()?;
    assert_eq!(component.selected_profile().unwrap().id, selected);
    assert_eq!(component.navigator.focused, Some(2));

    storage.delete(&selected)?;
    component.activate()?;
    assert_eq!(component.navigator.focused, Some(2));
    assert_eq!(component.selected_profile().unwrap().metadata.name, "Profile 2");

    let last = component.selected_profile().unwrap().id.clone();
    storage.delete(&last)?;
    component.activate()?;
    assert_eq!(component.navigator.focused, Some(1));

    component.update(ManageAction::ProfileSaved(inserted.clone()).into())?;
    assert_eq!(component.selected_profile().unwrap().id, inserted);
    Ok(())
}

#[test]
fn profile_view_and_enter_open_the_same_preview() -> Result<()> {
    let mut profile = profiles_component(1)?;
    let id = profile.selected_profile().unwrap().id.clone();

    let action = profile.handle_key_event(KeyCode::Char('o').into())?;
    assert!(
        matches!(action, Some(Action::Manage(ManageAction::ProfileOverridesRequest(target))) if target.id == id)
    );
    let action = profile.handle_key_event(KeyCode::Char('v').into())?;
    assert!(
        matches!(action, Some(Action::Manage(ManageAction::ProfileViewRequest(target))) if target.id == id)
    );

    let action = profile.handle_key_event(KeyEvent::from(KeyCode::Enter))?;
    let Some(Action::Manage(ManageAction::ProfileViewRequest(target))) = action else {
        panic!("Enter must open the profile preview");
    };
    assert_eq!(target.id, id);
    assert_eq!(target.metadata.name, "Profile 0");
    assert!(matches!(target.metadata.source, ProfileSource::Url { .. }));
    assert!(profile.handle_key_event(KeyEvent::from(KeyCode::Esc))?.is_none());
    Ok(())
}

#[test]
fn list_scrolls_pages_and_keeps_the_selection_visible() -> Result<()> {
    let mut component = profiles_component(30)?;
    render(&mut component)?;
    let last_name = component.profiles.last().map(|profile| profile.metadata.name.clone()).unwrap();
    component.handle_key_event(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT))?;
    assert_eq!(
        component.selected_profile().map(|profile| profile.metadata.name.as_str()),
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
    let mut component = profiles_component(30)?;
    let mut terminal = Terminal::new(TestBackend::new(80, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    // Percentage(40) of 80 columns: the list is 32 wide and the divider is x=32.
    assert_eq!(buffer[(32, 0)].symbol(), "↑");
    assert_eq!(buffer[(32, 11)].symbol(), "↓");
    assert_eq!(buffer[(31, 0)].symbol(), " ");

    let mut short = profiles_component(2)?;
    let mut terminal = Terminal::new(TestBackend::new(80, 12))?;
    terminal.draw(|frame| short.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    // Not scrollable: the plain divider stays and no scrollbar is drawn.
    assert_eq!(buffer[(32, 0)].symbol(), "│");
    Ok(())
}

#[tokio::test]
async fn delete_confirms_through_a_message_box_and_removes_only_the_target() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let storage = ProfileStorage::new(directory.path().to_path_buf());
    let input = directory.path().join("input.yaml");
    let contents = b"mode: rule\n";
    std::fs::write(&input, contents)?;
    let overrides = directory.path().join("overrides");
    std::fs::create_dir(&overrides)?;
    let shared = overrides.join("shared.yaml");
    std::fs::write(&shared, "mode: direct\n")?;
    let metadata = ProfileMetadata {
        name: "Example".into(),
        source: ProfileSource::File { path: input.clone() },
        overrides: vec!["shared".into()],
    };
    let snapshot = SourceSnapshot::try_from(contents.to_vec())?;
    let id = storage.create(&metadata, &snapshot)?;
    let other = storage.create(&metadata, &snapshot)?;
    let ctx = ComponentContext::test_ctx();
    let mut component = ProfileComponent::with_storage(&ctx, storage.clone());
    component.start()?;
    let index = component.profiles.iter().position(|profile| profile.id == id).unwrap();
    component.navigator.focused = Some(index);

    // Dismissing the message box keeps the profile.
    let Some(Action::MsgBox(request)) = component.handle_key_event(KeyCode::Char('d').into())?
    else {
        panic!("expected a confirmation");
    };
    assert_eq!(request.title, "titles.profile_delete");
    drop(request);
    assert!(component.update(Action::Tick)?.is_none());
    assert_eq!(storage.scan()?.entries.len(), 2);

    // Confirming deletes only the target; the source file and the shared override stay.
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
    assert_eq!(component.profiles.len(), 1);
    assert_eq!(component.selected_profile().unwrap().id, other);
    let entries = storage.scan()?.entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, other);
    assert_eq!(std::fs::read(input)?, contents);
    assert_eq!(std::fs::read_to_string(shared)?, "mode: direct\n");
    Ok(())
}

#[test]
fn list_names_fit_the_available_columns() {
    assert_eq!(ellipsize("测试", 4), "测试");
    assert_eq!(ellipsize("测试", 3), "测…");
    assert_eq!(ellipsize("a👩‍💻bc", 3), "a…");
    assert_eq!(ellipsize("long", 1), "…");
    assert_eq!(ellipsize("long", 0), "");
}

#[test]
fn applied_profiles_are_marked_in_the_list_and_the_details() -> Result<()> {
    let mut component = profiles_component(2)?;
    let record = AppliedRecord {
        profile: component.profiles[0].id.clone(),
        name: "Profile 0".into(),
        sha256: String::new(),
        config_path: Default::default(),
        reloaded: true,
        applied_at: 0,
    };
    // Wide enough for the longest `Configuration` row to stay unclipped.
    let mut terminal = Terminal::new(TestBackend::new(120, 12))?;
    fn render(
        component: &mut ProfileComponent,
        terminal: &mut Terminal<TestBackend>,
    ) -> (String, Vec<Color>) {
        terminal.draw(|frame| component.draw(frame, frame.area()).unwrap()).unwrap();
        let buffer = terminal.backend().buffer();
        let text = buffer.content.iter().map(|cell| cell.symbol()).collect();
        let markers =
            buffer.content.iter().filter(|cell| cell.symbol() == "●").map(|cell| cell.fg).collect();
        (text, markers)
    }
    let configuration = |status: &str| format!("{}: {}", t!("ui.configuration"), t!(status));

    // The details row describes the selected Profile.
    for (applied, status) in [
        (
            AppliedState::Applied { record: record.clone(), candidate_changed: false },
            "profile.applied.current",
        ),
        (
            AppliedState::Applied { record: record.clone(), candidate_changed: true },
            "profile.applied.candidate_changed",
        ),
        (AppliedState::FileChanged(record.clone()), "profile.applied.file_changed"),
    ] {
        component.applied = applied;
        let text = render(&mut component, &mut terminal).0;
        assert!(text.contains("● Profile 0"));
        assert!(text.contains(&configuration(status)), "{text}");
    }

    // The highlighted row takes the selection color, so check the marker on another row.
    component.handle_key_event(KeyCode::Down.into())?;
    for (applied, color) in [
        (AppliedState::Applied { record: record.clone(), candidate_changed: false }, Color::Green),
        (AppliedState::Applied { record: record.clone(), candidate_changed: true }, Color::Yellow),
        (AppliedState::FileChanged(record), Color::Yellow),
    ] {
        component.applied = applied;
        assert_eq!(render(&mut component, &mut terminal).1, vec![color]);
    }
    Ok(())
}

#[tokio::test]
async fn the_marker_follows_the_record_and_the_candidate() -> Result<()> {
    let data = tempfile::tempdir()?;
    let storage = ProfileStorage::new(data.path().to_path_buf());
    let input = data.path().join("input.yaml");
    let snapshot = SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?;
    let metadata = ProfileMetadata {
        name: "Example".into(),
        source: ProfileSource::File { path: input.clone() },
        overrides: Vec::new(),
    };
    let id = storage.create(&metadata, &snapshot)?;
    storage.create(&ProfileMetadata { name: "Other".into(), ..metadata }, &snapshot)?;
    let config = data.path().join("config.yaml");
    std::fs::write(&config, "mixed-port: 7891\n")?;
    let applied = AppliedStorage::new(data.path().to_path_buf());
    let mut record = AppliedRecord {
        profile: id.clone(),
        name: "Example".into(),
        sha256: sha256::hex_file(&config)?,
        config_path: config.clone(),
        reloaded: true,
        applied_at: 0,
    };
    applied.save(&record)?;

    let mut ctx = ComponentContext::test_ctx();
    Arc::make_mut(&mut ctx.config).manage = Some(ManageConfig::Direct(DirectConfig {
        paths: MihomoPaths {
            core_path: data.path().join("mihomo"),
            data_dir: data.path().to_path_buf(),
            config_path: config.clone(),
        },
        log_max_archives: 0,
    }));
    let mut component = ProfileComponent::with_storage(&ctx, storage.clone());
    component.applied_profile = AppliedProfile::with_root(data.path(), &ctx.config);
    component.start()?;
    assert_eq!(
        component.applied,
        AppliedState::Applied { record: record.clone(), candidate_changed: true },
        "the file differs from what the Profile produces now"
    );

    let request = component.handle_key_event(KeyCode::Char('v').into())?.context("open preview")?;
    std::fs::write(&config, view::preview_yaml(&ctx, storage, request).await?)?;
    record.sha256 = sha256::hex_file(&config)?;
    applied.save(&record)?;
    component.update(ManageAction::ProfileApplied.into())?;
    assert_eq!(
        component.applied,
        AppliedState::Applied { record: record.clone(), candidate_changed: false }
    );

    // Completion belongs to the updated Profile even after the selection moves.
    render(&mut component)?;
    for (port, candidate_changed) in [(7893, true), (7890, false)] {
        std::fs::write(&input, format!("mixed-port: {port}\n"))?;
        component.handle_key_event(KeyCode::Char('g').into())?;
        assert_eq!(component.selected_profile().unwrap().id, id);
        component.handle_key_event(KeyCode::Char('u').into())?;
        assert!(component.pending_update.is_some());
        component.handle_key_event(KeyCode::Down.into())?;
        assert_ne!(component.selected_profile().unwrap().id, id);
        tokio::time::timeout(Duration::from_secs(5), async {
            while component.pending_update.is_some() {
                component.update(Action::Tick)?;
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert_eq!(
            component.applied,
            AppliedState::Applied { record: record.clone(), candidate_changed }
        );
    }

    std::fs::write(&config, "mixed-port: 7892\n")?;
    component.update(ManageAction::ProfileApplied.into())?;
    assert_eq!(component.applied, AppliedState::FileChanged(record));
    Ok(())
}

#[test]
fn snapshot_status_keeps_the_saved_snapshot_visible_after_a_failed_update() {
    let mut component = ProfileComponent::with_storage(
        &ComponentContext::test_ctx(),
        ProfileStorage::new(Default::default()),
    );
    component.profiles.push(ProfileEntry {
        id: "example".into(),
        directory: "profiles/example".into(),
        metadata: ProfileMetadata {
            name: "Example".into(),
            source: ProfileSource::Url { url: "https://example.com/config".into() },
            overrides: Vec::new(),
        },
        has_snapshot: true,
    });
    let status = |component: &ProfileComponent| {
        let (line, error) = component.snapshot_status(&component.profiles[0]);
        (line.to_string(), error.map(str::to_owned))
    };

    assert_eq!(status(&component), ("Source snapshot: Saved".into(), None));
    let (send, receive) = oneshot::channel();
    component.pending_update =
        Some(PendingUpdate { profile_id: "example".into(), result: receive });
    assert_eq!(status(&component), ("Source snapshot: Saved · Updating".into(), None));

    send.send(Err(anyhow::anyhow!("Source unavailable"))).unwrap();
    component.poll_update();
    assert_eq!(
        status(&component),
        ("Source snapshot: Saved · Update failed".into(), Some("Source unavailable".into()))
    );
    let (send, receive) = oneshot::channel();
    component.pending_update =
        Some(PendingUpdate { profile_id: "example".into(), result: receive });
    send.send(Ok(())).unwrap();
    component.poll_update();
    assert_eq!(status(&component), ("Source snapshot: Saved · Updated".into(), None));
}

#[test]
fn override_summary_follows_selection_and_saved_bindings() -> Result<()> {
    let data = tempfile::tempdir()?;
    let storage = ProfileStorage::new(data.path().to_path_buf());
    let overrides = storage.override_storage();
    let entry = |name: &str| OverrideMetadata { name: name.to_owned(), ..Default::default() };
    let alpha = overrides.create(&entry("Alpha"))?;
    let beta = overrides.create(&entry("Beta"))?;
    let snapshot = SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?;
    let create_profile = |name: &str, overrides| {
        storage.create(
            &ProfileMetadata {
                name: name.to_owned(),
                source: ProfileSource::Url { url: "https://example.com/config".into() },
                overrides,
            },
            &snapshot,
        )
    };
    let missing = "override-missing".to_owned();
    let first = create_profile("First", vec![alpha.clone(), beta.clone(), missing.clone()])?;
    create_profile("Second", vec![beta.clone()])?;
    let mut component =
        ProfileComponent::with_storage(&ComponentContext::test_ctx(), storage.clone());
    let summary_text = |component: &ProfileComponent| {
        component.selected_override_summary.spans[2..]
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
    };
    component.start()?;
    assert_eq!(summary_text(&component), "Alpha → Beta → ⚠ override-missing");
    assert_eq!(
        component.selected_override_summary.spans.last().unwrap().style.fg,
        Some(Color::Yellow)
    );
    render(&mut component)?;
    component.handle_key_event(KeyCode::Down.into())?;
    assert_eq!(summary_text(&component), "Beta");

    overrides.update(&beta, &entry("Renamed"))?;
    storage.update_overrides(&first, vec![beta, alpha, missing])?;
    component.update(ManageAction::ProfileSaved(first).into())?;
    assert_eq!(summary_text(&component), "Renamed → Alpha → ⚠ override-missing");
    Ok(())
}

#[test]
fn details_show_the_storage_path_below_the_name() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let mut component = profiles_in(&directory, 1)?;
    let expected =
        directory.path().join("profiles").join(&component.selected_profile().unwrap().id);
    let mut terminal = Terminal::new(TestBackend::new(240, 12))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    let row: String = (0..240).map(|x| buffer[(x, 1)].symbol()).collect();
    assert!(row.contains(&format!("Path: {}", expected.display())), "{row}");
    Ok(())
}

#[test]
fn profile_scan_reports_a_count_only_for_unreadable_entries() -> Result<()> {
    let data = tempfile::tempdir()?;
    let mut component = profiles_in(&data, 1)?;
    let directory = data.path().join("profiles");
    std::fs::create_dir(directory.join("broken"))?;
    component.activate()?;
    let warning = t!("ui.scan_warning", item = t!("tabs.profiles"), count = 1, error = "");
    assert!(component.scan_warning.as_deref().unwrap().starts_with(warning.as_ref()));

    std::fs::rename(&directory, data.path().join("backup"))?;
    std::fs::write(&directory, "")?;
    component.activate()?;
    let failure = t!("ui.scan_failed", item = t!("tabs.profiles"), error = "");
    assert!(component.scan_warning.as_deref().unwrap().starts_with(failure.as_ref()));
    assert_eq!(component.profiles.len(), 1);
    Ok(())
}
