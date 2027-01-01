use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use async_trait::async_trait;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::*;
use crate::api::Api;
use crate::components::manage::applied::AppliedProfile;
use crate::config::{Config, ManageConfig, MihomoApiConfig, default_config};
use crate::mihomo::{DirectConfig, MihomoPaths};
use crate::store::manage::applied::AppliedStorage;
use crate::store::manage::profile::{ProfileMetadata, ProfileSource, SourceSnapshot};
use crate::utils::{atomic_file, sha256};

#[tokio::test]
async fn cancelled_apply_restores_the_preview_without_reporting_an_error() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, mut actions) = ready_preview(&data).await?;
    let ready_shortcuts = popup.shortcuts();

    assert!(matches!(
        popup.handle_key_event(KeyCode::Enter.into())?,
        Some(Action::RefreshShortcuts)
    ));
    assert!(matches!(wait_for_view_action(&mut popup).await?, Action::RefreshShortcuts));
    assert!(matches!(popup.view.as_ref().unwrap().stage, Stage::Applying { .. }));
    assert!(matches!(wait_for_view_action(&mut popup).await?, Action::RefreshShortcuts));

    let view = popup.view.as_ref().unwrap();
    assert!(matches!(view.stage, Stage::Ready));
    assert!(view.notice.is_none());
    assert_eq!(popup.shortcuts(), ready_shortcuts);
    assert!(actions.try_recv().is_err(), "a cancelled Apply must not report an error");
    Ok(())
}

async fn ready_preview(
    data: &tempfile::TempDir,
) -> Result<(ProfileViewComponent, mpsc::UnboundedReceiver<Action>)> {
    let storage = ProfileStorage::new(data.path().to_path_buf());
    storage.create(
        &ProfileMetadata {
            name: "Example".into(),
            source: ProfileSource::File { path: data.path().join("source.yaml") },
            overrides: Vec::new(),
        },
        &SourceSnapshot::try_from(b"mixed-port: 7890\nrules: ['MATCH,REJECT']\n".to_vec())?,
    )?;
    let entry = storage.scan()?.entries.remove(0);
    let config = Config {
        mihomo: MihomoApiConfig {
            endpoint: "http://127.0.0.1:1".parse()?,
            secret: Some("sample-value".into()),
        },
        manage: Some(ManageConfig::Direct(DirectConfig {
            paths: MihomoPaths {
                core_path: data.path().join("mihomo"),
                data_dir: data.path().to_path_buf(),
                config_path: data.path().join("runtime.yaml"),
            },
            log_max_archives: 0,
        })),
        ..default_config()?
    };
    let mut ctx = ComponentContext::test_ctx();
    let (sender, actions) = mpsc::unbounded_channel();
    ctx.actions = sender;
    ctx.config = Arc::new(config);
    let mut popup = ProfileViewComponent::new(&ctx);
    popup.applier = Some(Arc::new(CancelledApplier));
    popup.applied_profile = AppliedProfile::with_root(data.path(), &ctx.config);
    popup.profile_storage = storage;
    assert!(matches!(
        popup.update(ManageAction::ProfileViewRequest(Arc::new(entry)).into())?,
        Some(Action::RefreshShortcuts)
    ));
    wait_for_preview(&mut popup).await?;
    Ok((popup, actions))
}

#[tokio::test]
async fn opening_the_viewer_preserves_preview_scroll() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, _) = ready_preview(&data).await?;
    let candidate_yaml = popup.view.as_ref().unwrap().candidate.as_ref().unwrap().yaml.clone();
    let second_line = candidate_yaml.lines().nth(1).context("candidate second line")?;
    let first_char = second_line.chars().next().context("second line first char")?;
    let second_char = second_line.chars().nth(1).context("second line second char")?;
    let mut terminal = Terminal::new(TestBackend::new(10, 2))?;
    terminal.draw(|frame| popup.view.as_mut().unwrap().draw_candidate(frame, frame.area()))?;
    assert_eq!(terminal.backend().buffer()[(0, 1)].symbol(), first_char.to_string());
    popup.handle_key_event(KeyCode::Right.into())?;
    popup.handle_key_event(KeyCode::Down.into())?;
    terminal.draw(|frame| popup.view.as_mut().unwrap().draw_candidate(frame, frame.area()))?;
    assert_eq!(terminal.backend().buffer()[(0, 0)].symbol(), second_char.to_string());

    let action =
        popup.handle_key_event(KeyCode::Char('v').into())?.context("expected a viewer preview")?;
    let Action::SpawnExternalEditor { editor, filepath } = &action else {
        panic!("expected a viewer preview");
    };
    assert_eq!(editor, &crate::utils::editor::resolve_viewer());
    assert_eq!(fs::read(filepath)?, candidate_yaml.as_bytes());
    assert!(popup.update(action)?.is_none());
    let view = popup.view.as_ref().unwrap();
    assert_eq!(view.horizontal_scroll, 1);
    assert_eq!(view.scroller.pos(), 1);
    Ok(())
}

#[tokio::test]
async fn preview_warns_about_wildcard_overrides_until_a_secret_is_injected() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, _) = ready_preview(&data).await?;
    let id = popup.view.as_ref().unwrap().id.clone();
    let binding = popup.profile_storage.override_storage().create(&yaml_serde::from_str(
        "name: API\noverrides: {external-controller: '0.0.0.0:8080'}",
    )?)?;
    popup.profile_storage.update_overrides(&id, vec![binding])?;
    let mut terminal = Terminal::new(TestBackend::new(80, 18))?;
    for (secret, warn) in [(None, true), (Some("sample-value".into()), false)] {
        popup.api.secret = secret;
        popup.handle_key_event(KeyCode::Enter.into())?;
        wait_for_preview(&mut popup).await?;
        terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
        let cells = terminal.backend().buffer().content();
        let text: String = cells.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains(rust_i18n::t!("profile.view.candidate_changed").as_ref()));
        assert_eq!(text.contains(rust_i18n::t!("profile.view.unprotected_api").as_ref()), warn);
        assert_eq!(
            cells
                .iter()
                .any(|cell| cell.symbol() == "⚠" && cell.fg == ratatui::style::Color::Yellow),
            warn
        );
    }
    Ok(())
}

#[tokio::test]
async fn changed_bindings_require_confirmation_before_writing() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, _) = ready_preview(&data).await?;
    let runtime = data.path().join("runtime.yaml");
    fs::write(&runtime, "mixed-port: 7890\n")?;
    let id = popup.view.as_ref().unwrap().id.clone();
    let overrides = popup.profile_storage.override_storage();
    let binding =
        overrides.create(&yaml_serde::from_str("name: Last\noverrides: {mixed-port: 7893}")?)?;
    popup.profile_storage.update_overrides(&id, vec![binding])?;
    popup.handle_key_event(KeyCode::Enter.into())?;
    wait_for_preview(&mut popup).await?;
    let view = popup.view.as_ref().unwrap();
    assert!(matches!(view.stage, Stage::Ready));
    assert!(matches!(view.notice, Some(Notice::Changed)));
    assert!(view.candidate.as_ref().unwrap().yaml.contains("mixed-port: 7893"));
    assert_eq!(fs::read_to_string(&runtime)?, "mixed-port: 7890\n");
    // The second Enter starts Apply. The test applier then cancels it.
    popup.handle_key_event(KeyCode::Enter.into())?;
    wait_for_preview(&mut popup).await?;
    assert!(matches!(popup.view.as_ref().unwrap().stage, Stage::Applying { .. }));
    wait_for_preview(&mut popup).await?;
    Ok(())
}

#[tokio::test]
async fn reload_progress_allows_scrolling_and_success_invalidates_core_state() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, mut actions) = ready_preview(&data).await?;
    let runtime = data.path().join("runtime.yaml");
    let listener = mock_version_server(&mut popup, runtime.clone()).await?;
    let mut terminal = Terminal::new(TestBackend::new(10, 2))?;
    let confirmed_yaml = Arc::clone(&popup.view.as_ref().unwrap().candidate.as_ref().unwrap().yaml);
    let (reload_visible, wait_for_reload) = oneshot::channel();
    let serve_version = async {
        let mut socket = accept_version_request(&listener).await?;
        assert_eq!(fs::read(&runtime)?, confirmed_yaml.as_bytes());
        wait_for_reload.await?;
        let body = r#"{"meta":true,"version":"v0.0.0"}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await?;
        Ok::<_, anyhow::Error>(())
    };
    popup.handle_key_event(KeyCode::Enter.into())?;
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::try_join!(serve_version, async {
            wait_for_preview(&mut popup).await?;
            assert!(matches!(
                popup.view.as_ref().unwrap().stage,
                Stage::Applying { step: ApplyStep::Validate, .. }
            ));
            loop {
                assert!(popup.update(Action::Tick)?.is_none(), "progress keeps the same shortcuts");
                if matches!(
                    popup.view.as_ref().unwrap().stage,
                    Stage::Applying { step: ApplyStep::Reload, .. }
                ) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            terminal.draw(|frame| {
                popup.view.as_mut().unwrap().draw_candidate(frame, frame.area());
            })?;
            assert_eq!(popup.shortcuts().len(), 1);
            popup.handle_key_event(KeyCode::Right.into())?;
            popup.handle_key_event(KeyCode::Down.into())?;
            let view = popup.view.as_ref().unwrap();
            assert_eq!(view.horizontal_scroll, 1);
            assert_eq!(view.scroller.pos(), 1);
            for key in [KeyCode::Enter, KeyCode::Esc, KeyCode::Char('v')] {
                assert!(popup.handle_key_event(key.into())?.is_none());
            }
            assert!(matches!(
                popup.view.as_ref().unwrap().stage,
                Stage::Applying { step: ApplyStep::Reload, .. }
            ));
            let _ = reload_visible.send(());
            wait_for_preview(&mut popup).await
        })
    })
    .await??;
    assert!(matches!(
        popup.view.as_ref().unwrap().notice,
        Some(Notice::Applied(ApplyStep::Reload))
    ));
    assert_eq!(fs::read(runtime)?, confirmed_yaml.as_bytes());

    assert!(matches!(actions.try_recv()?, Action::CoreStateChanged));
    assert!(matches!(actions.try_recv()?, Action::Manage(ManageAction::ProfileApplied)));
    assert!(AppliedStorage::new(data.path().to_path_buf()).load().unwrap().reloaded);
    Ok(())
}

#[tokio::test]
async fn write_failure_returns_only_the_error_without_invalidating_core_state() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, mut actions) = ready_preview(&data).await?;
    let file = data.path().join("not-a-directory");
    fs::write(&file, "")?;
    mock_version_server(&mut popup, file.join("runtime.yaml")).await?;
    popup.handle_key_event(KeyCode::Enter.into())?;
    wait_for_preview(&mut popup).await?;
    let Action::Error(message) = wait_for_view_action(&mut popup).await? else {
        panic!("expected an Apply error message");
    };
    assert_eq!(message.title, "actions.apply_profile");
    assert!(matches!(
        popup.view.as_ref().unwrap().notice,
        Some(Notice::ApplyFailed(ApplyStep::Write))
    ));
    assert!(actions.try_recv().is_err());
    Ok(())
}

#[tokio::test]
async fn reload_failure_keeps_written_config_and_restores_preview_shortcuts() -> Result<()> {
    let data = tempfile::tempdir()?;
    let runtime = data.path().join("runtime.yaml");
    fs::write(&runtime, b"mixed-port: 7890\n")?;

    let (mut popup, mut actions) = ready_preview(&data).await?;
    let listener = mock_version_server(&mut popup, runtime.clone()).await?;
    let mut terminal = Terminal::new(TestBackend::new(6, 2))?;
    terminal.draw(|frame| popup.view.as_mut().unwrap().draw_candidate(frame, frame.area()))?;
    popup.handle_key_event(KeyCode::Right.into())?;
    let candidate = popup.view.as_ref().unwrap().candidate.as_ref().unwrap();
    let yaml = Arc::clone(&candidate.yaml);
    // A previous failed reload must not prevent a retry with the same bytes.
    fs::write(&runtime, yaml.as_bytes())?;
    popup.applied_profile.record(
        &popup.view.as_ref().unwrap().id,
        "Example",
        sha256::hex_file(&runtime)?,
        false,
    );
    let ready_shortcuts = popup.shortcuts();

    popup.handle_key_event(KeyCode::Enter.into())?;
    let serve_error = async {
        let mut socket = accept_version_request(&listener).await?;
        assert_eq!(fs::read(&runtime)?, yaml.as_bytes());
        let body = "Core is unavailable for maintenance";
        let response = format!(
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await?;
        Ok::<_, anyhow::Error>(())
    };
    let (_, action) = tokio::try_join!(serve_error, async {
        wait_for_preview(&mut popup).await?;
        wait_for_view_action(&mut popup).await
    })?;
    let Action::Error(message) = action else {
        panic!("expected an Apply error message");
    };
    assert_eq!(message.title, "actions.apply_profile");
    assert!(message.message.contains("GET /version failed after writing"));
    assert!(message.message.contains("HTTP status error (503"));
    assert!(message.message.contains("Core is unavailable for maintenance"));
    assert!(matches!(actions.try_recv()?, Action::Manage(ManageAction::ProfileApplied)));
    assert!(!AppliedStorage::new(data.path().to_path_buf()).load().unwrap().reloaded);
    assert!(actions.try_recv().is_err());
    assert!(popup.update(Action::Tick)?.is_none());

    let view = popup.view.as_ref().unwrap();
    assert!(matches!(view.stage, Stage::Ready));
    assert!(matches!(view.notice, Some(Notice::ApplyFailed(ApplyStep::Reload))));
    assert_eq!(view.horizontal_scroll, 1);
    assert_eq!(view.candidate.as_ref().unwrap().yaml, yaml);
    assert_eq!(fs::read(&runtime)?, yaml.as_bytes());
    assert_eq!(popup.shortcuts(), ready_shortcuts);

    let mut terminal = Terminal::new(TestBackend::new(48, 12))?;
    terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
    let screen: String =
        terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(!screen.contains("503"));
    Ok(())
}

#[tokio::test]
async fn skipping_an_apply_only_notifies_when_the_marker_moves() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, mut actions) = ready_preview(&data).await?;
    let runtime = data.path().join("runtime.yaml");
    let yaml = &popup.view.as_ref().unwrap().candidate.as_ref().unwrap().yaml;
    fs::write(&runtime, yaml.as_bytes())?;
    popup.applied_profile.record("other", "Other", sha256::hex_file(&runtime)?, true);

    for reassigned in [true, false] {
        popup.handle_key_event(KeyCode::Enter.into())?;
        wait_for_preview(&mut popup).await?;
        let view = popup.view.as_ref().unwrap();
        assert!(matches!(view.stage, Stage::Ready));
        assert!(matches!(view.notice, Some(Notice::Unchanged)));
        if reassigned {
            assert!(matches!(actions.try_recv()?, Action::Manage(ManageAction::ProfileApplied)));
        }
        assert!(actions.try_recv().is_err());
    }
    Ok(())
}

#[tokio::test]
async fn a_failed_recheck_keeps_the_previous_preview() -> Result<()> {
    let data = tempfile::tempdir()?;
    let (mut popup, mut actions) = ready_preview(&data).await?;
    let view = popup.view.as_ref().unwrap();
    let yaml = Arc::clone(&view.candidate.as_ref().unwrap().yaml);
    popup.profile_storage.delete(&view.id)?;
    popup.handle_key_event(KeyCode::Enter.into())?;
    let Action::Error(message) = wait_for_view_action(&mut popup).await? else {
        panic!("expected a preview error");
    };
    assert_eq!(message.title, "actions.view_preview");
    let view = popup.view.as_ref().unwrap();
    assert!(matches!(view.stage, Stage::Ready));
    assert_eq!(view.candidate.as_ref().unwrap().yaml, yaml);
    assert!(actions.try_recv().is_err());
    Ok(())
}

pub(in crate::components::manage::profile) async fn preview_yaml(
    ctx: &ComponentContext,
    storage: ProfileStorage,
    request: Action,
) -> Result<String> {
    let mut popup = ProfileViewComponent::new(ctx);
    popup.profile_storage = storage;
    popup.update(request)?;
    wait_for_preview(&mut popup).await?;
    let Some(Action::SpawnExternalEditor { filepath, .. }) =
        popup.handle_key_event(KeyCode::Char('v').into())?
    else {
        anyhow::bail!("expected a viewer preview");
    };
    Ok(fs::read_to_string(filepath)?)
}

async fn mock_version_server(
    popup: &mut ProfileViewComponent,
    path: PathBuf,
) -> Result<TcpListener> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let config = Config {
        mihomo: MihomoApiConfig {
            endpoint: format!("http://{}", listener.local_addr()?).parse()?,
            secret: None,
        },
        ..default_config()?
    };
    popup.applier = Some(Arc::new(TestApplier { api: Api::new(&config)?, path }));
    Ok(listener)
}

async fn accept_version_request(listener: &TcpListener) -> Result<TcpStream> {
    let (mut socket, _) = listener.accept().await?;
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(socket.read_u8().await?);
    }
    assert!(request.starts_with(b"GET /version "));
    Ok(socket)
}

struct TestApplier {
    api: Api,
    path: PathBuf,
}

#[async_trait]
impl ProfileApplier for TestApplier {
    async fn apply(&self, request: ApplyProfile) -> Result<(), BackendError> {
        let _ = request.progress.send(ApplyEvent::Started(ApplyStep::Write));
        atomic_file::write(&self.path, request.yaml.as_bytes())?;
        let _ = request.progress.send(ApplyEvent::Started(ApplyStep::Reload));
        self.api.get_version().await.context("GET /version failed after writing")?;
        Ok(())
    }
}

struct CancelledApplier;

#[async_trait]
impl ProfileApplier for CancelledApplier {
    async fn apply(&self, _: ApplyProfile) -> Result<(), BackendError> {
        Err(BackendError::Cancelled)
    }
}

async fn wait_for_preview(popup: &mut ProfileViewComponent) -> Result<()> {
    let action = wait_for_view_action(popup).await?;
    assert!(matches!(action, Action::RefreshShortcuts), "unexpected preview action: {action:?}");
    Ok(())
}

async fn wait_for_view_action(popup: &mut ProfileViewComponent) -> Result<Action> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(action) = popup.update(Action::Tick)? {
                return Ok(action);
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await?
}
