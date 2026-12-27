use std::path::Path;

use rust_i18n::t;

use super::*;
use crate::config::{Config, default_config};
use crate::mihomo::{CoreSnapshot, DirectConfig, MihomoPaths, ServiceConfig};
#[test]
fn disabled_management_shows_the_active_tui_config_and_both_modes() {
    let mut ctx = ComponentContext::test_ctx();
    ctx.config_path = "/tmp/custom tui.yaml".into();
    let component = ServiceComponent::new(&ctx);
    let lines = component.details();
    let text = lines.iter().map(Line::to_string).collect::<Vec<_>>().join("\n");
    assert!(text.contains("/tmp/custom tui.yaml"));
    assert!(text.contains("`manage`"));
    assert!(text.lines().any(|line| line.starts_with("direct ")));
    assert!(text.lines().any(|line| line.starts_with("service ")));
}

#[test]
fn details_group_mihomo_paths_and_mode_specific_files() -> Result<()> {
    let mut ctx = service_context(Path::new("/etc/mihomo/config.yaml"))?;
    let Some(ManageConfig::Service(service)) = &ctx.config.manage else { unreachable!() };
    let paths = service.paths.clone();
    let direct = ManageConfig::Direct(DirectConfig { paths, log_max_archives: 0 });
    for (manage, section) in [
        (ctx.config.manage.clone(), Some("systemd")),
        (None, None),
        (Some(direct), cfg!(target_os = "linux").then_some("Mihomo TUI")),
    ] {
        Arc::make_mut(&mut ctx.config).manage = manage;
        let component = ServiceComponent::new(&ctx);
        let lines = component.details().iter().map(Line::to_string).collect::<Vec<_>>();
        if ctx.config.manage.is_some() {
            assert!(lines[0].starts_with(t!("service.mode").as_ref()));
            assert!(lines[1].starts_with(t!("service.status").as_ref()));
            assert_eq!(lines[3], "Mihomo");
            assert!(lines[4].starts_with(t!("service.executable").as_ref()));
            assert_eq!(lines.get(8).map(String::as_str), section);
        }
        for key in ["service.runtime_files", "service.persistent_files"] {
            assert_eq!(
                lines.iter().any(|line| line.starts_with(t!(key).as_ref())),
                section == Some("Mihomo TUI")
            );
        }
    }
    Ok(())
}

fn service_component() -> Result<ServiceComponent> {
    let ctx = service_context(Path::new("/etc/mihomo/config.yaml"))?;
    Ok(ServiceComponent::new(&ctx))
}

fn service_context(config_path: &Path) -> Result<ComponentContext> {
    let mut ctx = ComponentContext::test_ctx();
    ctx.config = Arc::new(Config {
        manage: Some(ManageConfig::Service(ServiceConfig {
            paths: MihomoPaths {
                core_path: PathBuf::from("/usr/bin/mihomo"),
                data_dir: PathBuf::from("/var/lib/mihomo"),
                config_path: config_path.to_owned(),
            },
            starts_at_boot: false,
            unit_name: Default::default(),
        })),
        ..default_config()?
    });
    Ok(ctx)
}

fn unit_status(component: &ServiceComponent) -> ServiceStatus {
    let Some(ManageConfig::Service(config)) = &component.manage else { unreachable!() };
    ServiceStatus {
        unit_name: config.unit_name.clone(),
        installed: true,
        loaded: Some(true),
        starts_at_boot: Some(true),
        managed: true,
        unit_path: Some("/etc/systemd/system/mihomo-tui.service".into()),
        paths: Some(config.paths.clone()),
        path_matches: Some(config.paths.compare(&config.paths)),
        config_path_allowed: true,
    }
}

fn poll(component: &mut ServiceComponent, core: CoreStatus, service: ServiceStatus) {
    let action = CoreAction::Status;
    let (operation, result) = CoreOperation::new(component.manager.clone().unwrap(), action);
    component.pending = Some(PendingOperation { action, result });
    operation.result.try_send(Ok(Some(CoreSnapshot { core, service: Some(service) }))).unwrap();
    component.refresh();
}

#[test]
fn unit_details_include_only_differing_service_paths_in_the_warning() -> Result<()> {
    let mut component = service_component()?;
    let mut unit = unit_status(&component);
    let configured = unit.paths.as_ref().unwrap().clone();
    let actual = unit.paths.as_mut().unwrap();
    actual.config_path = "/other/config.yaml".into();
    unit.path_matches = Some(actual.compare(&configured));
    poll(&mut component, CoreStatus::Running(42), unit);

    let details = component.details().iter().map(Line::to_string).collect::<Vec<_>>().join("\n");
    assert!(details.contains("/etc/mihomo/config.yaml"));
    assert!(details.contains("/etc/systemd/system/mihomo-tui.service"));
    assert!(details.contains("PID 42"));
    assert!(details.contains(t!("ui.yes").as_ref()));
    let notices = component.notices();
    assert_eq!(notices.len(), 2);
    assert_eq!(
        notices[0].to_string(),
        format!("⚠ {}", t!("service.paths_mismatch", command = "mihomo-tui core install"))
    );
    assert!(!notices[1].to_string().starts_with('⚠'));
    assert!(notices[1].to_string().contains("/other/config.yaml"));
    Ok(())
}

#[test]
fn warning_fits_the_minimum_terminal_and_clears_on_refresh() -> Result<()> {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    let mut component = service_component()?;
    let mut unit = unit_status(&component);
    unit.config_path_allowed = false;
    poll(&mut component, CoreStatus::Stopped, unit);
    let lines = component.details();
    assert_eq!(lines[2].width(), 0);
    let warning = lines[3].to_string();
    assert!(warning.contains("SAFE_PATHS"));
    assert!(warning.contains("`mihomo-tui core install`"));
    assert_eq!(lines[4].width(), 0);
    assert_eq!(lines[5].to_string(), "Mihomo");
    // The header and the Manage tab border leave 78 × 15 cells at 80 × 18.
    let mut terminal = Terminal::new(TestBackend::new(78, 15))?;
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    let buffer = terminal.backend().buffer();
    let text = buffer.content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(text.contains("SAFE_PATHS"));
    assert!(text.contains("`mihomo-tui core install`"));
    assert!(buffer.content.iter().any(|cell| cell.symbol() == "⚠" && cell.fg == Color::Yellow));

    let fixed = unit_status(&component);
    poll(&mut component, CoreStatus::Running(42), fixed);
    terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;
    assert!(!terminal.backend().buffer().content.iter().any(|cell| cell.fg == Color::Yellow));
    Ok(())
}

#[test]
fn missing_and_unreadable_units_have_distinct_messages() -> Result<()> {
    let mut component = service_component()?;
    let mut unit = unit_status(&component);
    unit.paths = None;
    unit.path_matches = None;
    unit.loaded = Some(false);
    unit.managed = false;
    poll(&mut component, CoreStatus::Stopped, unit);
    assert_eq!(component.notices()[0].to_string(), format!("⚠ {}", t!("service.not_loaded")));
    assert_eq!(component.notices()[1].to_string(), format!("⚠ {}", t!("service.paths_unknown")));

    let unit = component.service_status.as_mut().unwrap();
    unit.installed = false;
    unit.loaded = None;
    unit.starts_at_boot = None;
    unit.unit_path = None;
    assert!(component.details()[1].to_string().contains(t!("service.not_installed").as_ref()));
    assert_eq!(component.notices().len(), 1);
    assert!(component.notices()[0].to_string().contains("`mihomo-tui core install`"));
    Ok(())
}

#[test]
fn service_controls_wait_for_the_app_to_return_the_terminal() -> Result<()> {
    let mut component = service_component()?;
    for (key, expected) in
        [('s', CoreAction::Start), ('x', CoreAction::Stop), ('r', CoreAction::Restart)]
    {
        let key = KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE);
        let Some(Action::Manage(ManageAction::RunService(operation))) =
            component.handle_key_event(key)?
        else {
            panic!("expected the app to handle {expected:?}");
        };
        assert_eq!(operation.action, expected);
        assert!(component.handle_key_event(key)?.is_none());
        operation.result.try_send(Ok(Some(CoreStatus::Stopped.into()))).unwrap();
        component.update(ManageAction::RunService(operation).into())?;
        assert!(component.pending.is_none());
        assert!(matches!(component.status, Some(Ok(CoreStatus::Stopped))));
    }
    Ok(())
}

#[test]
fn interrupted_status_poll_clears_pending_operation() -> Result<()> {
    let mut component = service_component()?;
    let action = CoreAction::Status;
    let (operation, result) = CoreOperation::new(component.manager.clone().unwrap(), action);
    component.pending = Some(PendingOperation { action, result });
    drop(operation);

    component.refresh();
    assert!(component.pending.is_none());
    assert!(matches!(component.status, Some(Err(_))));
    Ok(())
}

#[tokio::test]
async fn status_polling_pauses_while_another_sub_tab_is_visible() -> Result<()> {
    let mut component = service_component()?;
    component.start()?;
    assert!(component.pending.is_some(), "a visible sub tab polls its status");

    component.deactivate();
    component.pending = None;
    component.last_refresh_at = None;
    component.refresh();
    assert!(component.pending.is_none(), "a hidden sub tab must not start a new poll");

    component.activate()?;
    assert!(component.pending.is_some(), "returning to the sub tab polls its status");
    Ok(())
}
