use std::num::NonZeroUsize;

use super::*;
use crate::components::ComponentId;
use crate::models::sort::{ProxySortField, SortDir, SortSpec};
use crate::store::connections::{
    ALIVE_COLUMN_INDEX, CONNECTION_COLS, ConnectionsSetting, DEFAULT_CONNECTION_COL_INDICES,
};
use crate::store::query::QueryState;

fn connection_col_index(title: &str) -> usize {
    CONNECTION_COLS
        .iter()
        .position(|def| def.col.title.eq_ignore_ascii_case(title))
        .unwrap_or_else(|| panic!("connection column {title:?} should exist"))
}

#[cfg(core_manage)]
#[test]
fn github_mirror_prefixes_are_parsed_with_the_config() {
    for (prefix, valid) in [
        ("https://mirror.example", true),
        ("https://user:secret@mirror.example/proxy/", true),
        ("http://mirror.example", false),
        ("https://mirror.example/?key=value", false),
        ("https://mirror.example/#fragment", false),
    ] {
        let yaml = format!("mihomo-api: http://localhost\ngithub-mirrors: ['{prefix}']");
        let config = yaml_serde::from_str::<Config>(&yaml);
        assert_eq!(config.is_ok(), valid, "{prefix}");
        if let Ok(config) = config {
            assert!(!format!("{:?}", config.github_mirrors).contains("secret"));
        }
    }
}

#[test]
fn ui_language_is_optional_and_accepts_supported_languages() {
    for (settings, expected) in [
        ("", crate::i18n::Language::English),
        ("ui: {}", crate::i18n::Language::English),
        ("ui:\n  language: en", crate::i18n::Language::English),
        ("ui:\n  language: zh-CN", crate::i18n::Language::SimplifiedChinese),
    ] {
        let config: Config =
            yaml_serde::from_str(&format!("mihomo-api: http://127.0.0.1:9090\n{settings}\n"))
                .unwrap();
        assert_eq!(config.ui.as_ref().and_then(|ui| ui.language).unwrap_or_default(), expected);
    }
    assert!(
        yaml_serde::from_str::<Config>(
            "mihomo-api: http://127.0.0.1:9090\nui:\n  language: invalid\n"
        )
        .is_err()
    );
}

#[test]
fn default_config_points_at_the_release_schema() {
    let directive = DEFAULT_CONFIG
        .lines()
        .find(|line| line.contains("yaml-language-server"))
        .expect("the default config should carry a schema directive");
    assert_eq!(directive, const_format::concatcp!("# yaml-language-server: $schema=", SCHEMA_URL));
}

#[test]
fn test_config_default() {
    let default_config: Config = yaml_serde::from_str(DEFAULT_CONFIG).unwrap();

    let config = load(None).unwrap();
    assert_eq!(config.mihomo.endpoint, default_config.mihomo.endpoint);
    assert_eq!(config.mihomo.secret, default_config.mihomo.secret);
    assert_eq!(config.mihomo_repo, default_config.mihomo_repo);
    assert_eq!(config.log_file, default_config.log_file);
    assert_eq!(config.log_level, default_config.log_level);
    assert!(config.ui.is_some());
    assert_eq!(
        config.ui.as_ref().unwrap().connections.as_ref().unwrap().columns,
        default_config.ui.as_ref().unwrap().connections.as_ref().unwrap().columns
    );
    assert_eq!(config.proxy_setting.test_url, default_config.proxy_setting.test_url);
    assert_eq!(config.proxy_setting.test_timeout, default_config.proxy_setting.test_timeout);
    assert_eq!(
        config.proxy_setting.latency_threshold,
        default_config.proxy_setting.latency_threshold
    );
    assert_eq!(
        config.proxy_setting.auto_terminate_connections,
        default_config.proxy_setting.auto_terminate_connections
    );
    assert_eq!(config.buffer.connections, default_config.buffer.connections);
    assert_eq!(config.buffer.logs, default_config.buffer.logs);
    assert_eq!(config.buffer.overview.memory, default_config.buffer.overview.memory);
    assert_eq!(config.buffer.overview.traffic, default_config.buffer.overview.traffic);
}

#[test]
fn test_config_existing_file() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
mihomo-secret: "secret"
log-file: /tmp/log.log
log-level: "info"
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let mut config = load(Some(cfg_path.0.clone())).unwrap();
    config.try_apply_runtime();

    assert_eq!(
        config.mihomo.endpoint,
        MihomoApiEndpoint::Http("http://localhost".parse().unwrap())
    );
    assert_eq!(config.mihomo.secret, Some("secret".to_owned()));
    assert_eq!(config.mihomo_repo, default_mihomo_repo());
    assert_eq!(config.log_file, Some("/tmp/log.log".to_owned()));
    assert_eq!(config.log_level, Some("info".to_owned()));

    drop(cfg_path);
}

#[cfg(core_manage)]
#[test]
fn direct_management_keeps_its_flat_shape() {
    let manage: ManageConfig = yaml_serde::from_str(
        "mode: direct
core-path: /usr/bin/mihomo
data-dir: /etc/mihomo
config-path: /etc/mihomo/config.yaml
log-max-archives: 3",
    )
    .unwrap();
    let ManageConfig::Direct(direct) = manage else { panic!("expected direct management") };
    assert_eq!(direct.paths.core_path, PathBuf::from("/usr/bin/mihomo"));
    assert_eq!(direct.paths.data_dir, PathBuf::from("/etc/mihomo"));
    assert_eq!(direct.paths.config_path, PathBuf::from("/etc/mihomo/config.yaml"));
    assert_eq!(direct.log_max_archives, 3);
}

#[cfg(core_manage)]
fn service_config(settings: &str) -> String {
    format!(
        "mihomo-api: http://127.0.0.1:9090
manage:
  mode: service
  core-path: bin/mihomo
  data-dir: mihomo/data
  config-path: mihomo/config.yaml
  {settings}
"
    )
}

#[cfg(core_manage)]
#[test]
fn load_resolves_service_paths_and_options() {
    let cfg_path = TempFile::new(temp_config_path());
    let base = cfg_path.0.parent().unwrap();
    for (settings, starts_at_boot, unit) in [
        ("", false, "mihomo-tui.service"),
        ("starts-at-boot: true\n  unit: my-mihomo.service", true, "my-mihomo.service"),
    ] {
        fs::write(&cfg_path.0, service_config(settings)).unwrap();
        let config = load(Some(cfg_path.0.clone())).unwrap();
        let Some(ManageConfig::Service(service)) = &config.manage else {
            panic!("expected service management");
        };
        assert_eq!(service.paths.core_path, base.join("bin/mihomo"));
        assert_eq!(service.paths.data_dir, base.join("mihomo/data"));
        assert_eq!(service.paths.config_path, base.join("mihomo/config.yaml"));
        assert_eq!(service.starts_at_boot, starts_at_boot);
        assert_eq!(service.unit_name.as_ref(), unit);
    }
}

#[cfg(core_manage)]
#[test]
fn invalid_service_unit_names_are_rejected() {
    let cfg_path = TempFile::new(temp_config_path());
    for unit in ["mihomo", "../mihomo.service", "-mihomo.service", "mihomo service"] {
        fs::write(&cfg_path.0, service_config(&format!("unit: {unit:?}"))).unwrap();
        assert!(load(Some(cfg_path.0.clone())).is_err(), "accepted the invalid unit name {unit:?}");
    }
}

#[cfg(all(core_manage, target_os = "linux"))]
#[test]
fn load_checks_the_normalized_data_directory_in_both_modes() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("tui.yaml");
    for mode in ["direct", "service"] {
        let yaml = |data_dir: &str| {
            format!(
                "mihomo-api: http://localhost
manage:
  mode: {mode}
  core-path: /usr/bin/mihomo
  config-path: /etc/mihomo/config.yaml
  data-dir: {data_dir}"
            )
        };
        fs::write(&file, yaml("/etc/mihomo/.."))?;
        let error = load(Some(file.clone())).expect_err("accepted /etc");
        assert!(error.to_string().contains("manage.data-dir"), "{error}");

        fs::write(&file, yaml("mihomo/my-data"))?;
        let loaded = load(Some(file.clone()))?;
        assert_eq!(
            loaded.manage.as_ref().unwrap().paths().data_dir,
            dir.path().join("mihomo/my-data")
        );
    }
    Ok(())
}

#[test]
fn test_mihomo_api_endpoint_parsing_cases() {
    let cases = [
        (
            "http://127.0.0.1:9090",
            Some(MihomoApiEndpoint::Http("http://127.0.0.1:9090".parse().unwrap())),
        ),
        (
            "HTTP://127.0.0.1:9090",
            Some(MihomoApiEndpoint::Http("http://127.0.0.1:9090".parse().unwrap())),
        ),
        (
            "Https://example.com",
            Some(MihomoApiEndpoint::Http("https://example.com".parse().unwrap())),
        ),
        (
            "unix:/run/mihomo.socket",
            Some(MihomoApiEndpoint::UnixSocket("/run/mihomo.socket".into())),
        ),
        ("unix:mihomo.socket", Some(MihomoApiEndpoint::UnixSocket("mihomo.socket".into()))),
        (r"\\.\pipe\mihomo", Some(MihomoApiEndpoint::WindowsNamedPipe(r"\\.\pipe\mihomo".into()))),
        ("", None),
        ("unix:", None),
        (r"\\.\pipe\", None),
        ("/run/mihomo.sock", None),
        ("mihomo.sock", None),
        ("localhost:9090", None),
        ("ftp://localhost", None),
        ("ws://localhost", None),
        ("file:///tmp/mihomo.sock", None),
    ];

    for (value, expected) in cases {
        let actual = value.parse::<MihomoApiEndpoint>();
        match expected {
            Some(expected) => assert_eq!(actual.unwrap(), expected, "failed case {value:?}"),
            None => assert!(actual.is_err(), "accepted {value:?}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn test_load_resolves_relative_unix_socket_from_config_directory() {
    let cfg_path = TempFile::new(temp_config_path());
    fs::write(&cfg_path.0, "mihomo-api: unix:mihomo.sock\n").unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    assert_eq!(
        config.mihomo.endpoint,
        MihomoApiEndpoint::UnixSocket(cfg_path.0.parent().unwrap().join("mihomo.sock"))
    );
}

#[test]
fn test_config_runtime_sidecar_overrides_runtime_fields() {
    let cfg_path = TempFile::new(temp_config_path());
    let runtime_path = TempFile::new(runtime::runtime_path_for(&cfg_path.0));

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    columns: ["Host"]
    source-ip-alias:
      192.168.1.11: laptop
  proxy-detail:
    sort: { field: Name }
    card-width: 22
  proxy-provider-detail:
    sort: { field: Name }
    card-width: 21
proxy-setting:
  test-url: https://example.com/base
  test-timeout: 1000
  latency-threshold: "500,1000"
  auto-terminate-connections: false
"#;
    let runtime_config = r#"
$schema-version: 2
ui:
  connections:
    columns: ["Rule", "SourceIP"]
    sort: { field: "SourceIP", dir: "desc" }
    source-ip-alias:
      192.168.1.10: phone
  proxy-detail:
    sort: { field: Latency, dir: asc }
    card-width: 40
  proxy-provider-detail:
    sort: { field: Latency, dir: asc }
    card-width: 32
proxy-setting:
  test-url: https://example.com/runtime
  test-timeout: 3000
  latency-threshold: "200,800"
  auto-terminate-connections: true
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();
    fs::write(&runtime_path.0, runtime_config).unwrap();

    let mut config = load(Some(cfg_path.0.clone())).unwrap();
    config.try_apply_runtime();

    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    assert_eq!(connections.columns.as_ref().unwrap(), &vec!["Rule", "SourceIP"]);
    assert_eq!(
        connections.sort.as_ref().map(|sort| (&sort.field, sort.dir)),
        Some((&"SourceIP".to_owned(), SortDir::Desc))
    );
    let aliases = connections.source_ip_alias.as_ref().unwrap();
    assert_eq!(aliases.get("192.168.1.10"), Some(&"phone".to_owned()));
    assert_eq!(aliases.len(), 1);
    let detail = config.ui.as_ref().unwrap().proxy_detail.as_ref().unwrap();
    assert_eq!(detail.card_width, Some(40));
    assert_eq!(detail.sort.as_ref().map(|sort| sort.field), Some(ProxySortField::Latency));
    let provider_detail = config.ui.as_ref().unwrap().proxy_provider_detail.as_ref().unwrap();
    assert_eq!(provider_detail.card_width, Some(32));
    assert_eq!(provider_detail.sort.as_ref().map(|sort| sort.field), Some(ProxySortField::Latency));
    assert_eq!(config.proxy_setting.test_url, "https://example.com/runtime");
    assert_eq!(config.proxy_setting.test_timeout.get(), 3000);
    assert_eq!(config.proxy_setting.latency_threshold, LatencyThreshold { medium: 200, high: 800 });
    assert!(config.proxy_setting.auto_terminate_connections);

    drop(runtime_path);
    drop(cfg_path);
}

#[test]
fn test_runtime_config_boolean_and_default() {
    for (setting, expected) in
        [("", true), ("runtime-config: true", true), ("runtime-config: false", false)]
    {
        let yaml = format!("mihomo-api: http://localhost\n{setting}\n");
        let config: Config = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(config.runtime_config, expected);
    }
    for value in ["null", "1", "[]", "{}", "'false'"] {
        let yaml = format!("mihomo-api: http://localhost\nruntime-config: {value}\n");
        assert!(yaml_serde::from_str::<Config>(&yaml).is_err(), "accepted {value}");
    }
}

#[test]
fn test_disabled_runtime_config_skips_sidecar_and_can_be_reenabled() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.yaml");
    let runtime_path = runtime::runtime_path_for(&cfg_path);
    fs::write(&cfg_path, "mihomo-api: http://localhost\nruntime-config: false\nproxy-setting:\n  test-url: https://example.com/base\n").unwrap();
    let sidecar = "$schema-version: 2\nproxy-setting:\n  test-url: https://example.com/runtime\n";
    fs::write(&runtime_path, sidecar).unwrap();

    let mut config = load(Some(cfg_path)).unwrap();
    config.try_apply_runtime();
    assert_eq!(config.proxy_setting.test_url, "https://example.com/base");
    assert_eq!(fs::read_to_string(&runtime_path).unwrap(), sidecar);

    config.config.runtime_config = true;
    config.try_apply_runtime();
    assert_eq!(config.proxy_setting.test_url, "https://example.com/runtime");

    config.config.runtime_config = false;
    fs::write(&runtime_path, "invalid: [").unwrap();
    config.try_apply_runtime();
    assert_eq!(config.proxy_setting.test_url, "https://example.com/runtime");

    // A directory cannot be read as a sidecar; disabling must skip even that read.
    fs::remove_file(&runtime_path).unwrap();
    fs::create_dir(&runtime_path).unwrap();
    config.try_apply_runtime();
}

#[test]
fn test_config_runtime_sidecar_error_does_not_block_loading() {
    let cfg_path = TempFile::new(temp_config_path());
    let runtime_path = TempFile::new(runtime::runtime_path_for(&cfg_path.0));

    let custom_config = r#"
mihomo-api: "http://localhost"
proxy-setting:
  test-url: https://example.com/base
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();
    fs::write(&runtime_path.0, "{ unmatched: [\n").unwrap();

    let mut config = load(Some(cfg_path.0.clone())).unwrap();
    config.try_apply_runtime();

    assert_eq!(config.proxy_setting.test_url, "https://example.com/base");

    drop(runtime_path);
    drop(cfg_path);
}

#[test]
fn test_config_runtime_empty_connections_clears_base_settings() {
    let cfg_path = TempFile::new(temp_config_path());
    let runtime_path = TempFile::new(runtime::runtime_path_for(&cfg_path.0));

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    columns: ["Host"]
    sort: { field: "Host", dir: "asc" }
    column-widths: { Host: 20 }
    source-ip-alias:
      192.168.1.10: phone
"#;
    let runtime_config = r#"
$schema-version: 2
ui:
  connections: {}
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();
    fs::write(&runtime_path.0, runtime_config).unwrap();

    let mut config = load(Some(cfg_path.0.clone())).unwrap();
    config.try_apply_runtime();

    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    assert!(connections.columns.is_none());
    assert!(connections.sort.is_none());
    assert!(connections.source_ip_alias.is_none());
    assert!(connections.column_widths.is_none());
    let setting = ConnectionsSetting::try_from(connections).unwrap();
    assert!(setting.query_state.sort.is_none());
    assert!(setting.source_ip_alias.is_empty());
    assert!(setting.column_widths.is_empty());

    drop(runtime_path);
    drop(cfg_path);
}

#[test]
fn test_config_runtime_partial_connections_clears_missing_fields() {
    let cfg_path = TempFile::new(temp_config_path());
    let runtime_path = TempFile::new(runtime::runtime_path_for(&cfg_path.0));

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    columns: ["Host"]
    sort: { field: "Host", dir: "asc" }
    column-widths: { Host: 20 }
    source-ip-alias:
      192.168.1.10: phone
"#;
    let runtime_config = r#"
$schema-version: 2
ui:
  connections:
    columns: ["Host", "Rule"]
    column-widths: { Rule: 24 }
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();
    fs::write(&runtime_path.0, runtime_config).unwrap();

    let mut config = load(Some(cfg_path.0.clone())).unwrap();
    config.try_apply_runtime();

    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    assert_eq!(connections.columns.as_ref().unwrap(), &vec!["Host", "Rule"]);
    assert!(connections.sort.is_none());
    assert_eq!(connections.column_widths.as_ref().unwrap().len(), 1);
    assert_eq!(connections.column_widths.as_ref().unwrap()["Rule"].get(), 24);
    assert!(connections.source_ip_alias.is_none());
}

#[test]
fn test_config_runtime_empty_maps_clear_base_settings() {
    let cfg_path = TempFile::new(temp_config_path());
    let runtime_path = TempFile::new(runtime::runtime_path_for(&cfg_path.0));

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    column-widths: { Host: 20 }
    source-ip-alias:
      192.168.1.10: phone
"#;
    let runtime_config = r#"
$schema-version: 2
ui:
  connections:
    column-widths: {}
    source-ip-alias: {}
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();
    fs::write(&runtime_path.0, runtime_config).unwrap();

    let mut config = load(Some(cfg_path.0.clone())).unwrap();
    config.try_apply_runtime();

    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    assert!(connections.column_widths.as_ref().unwrap().is_empty());
    assert!(connections.source_ip_alias.as_ref().unwrap().is_empty());
    let setting = ConnectionsSetting::try_from(connections).unwrap();
    assert!(setting.column_widths.is_empty());
    assert!(setting.source_ip_alias.is_empty());
}

#[test]
fn test_config_custom_mihomo_repo() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
mihomo-repo: "example/mihomo"
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    assert_eq!(config.mihomo_repo, "example/mihomo");

    drop(cfg_path);
}

#[test]
fn test_config_proxy_setting_defaults_when_missing() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();

    assert_eq!(config.proxy_setting.test_url, ProxySetting::default().test_url);
    assert_eq!(config.proxy_setting.test_timeout, ProxySetting::default().test_timeout);
    assert_eq!(config.proxy_setting.latency_threshold, LatencyThreshold::default());
    assert!(!config.proxy_setting.auto_terminate_connections);

    drop(cfg_path);
}

#[test]
fn test_config_proxy_setting_partial_defaults() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
proxy-setting:
  test-timeout: 3000
  auto-terminate-connections: true
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();

    assert_eq!(config.proxy_setting.test_url, ProxySetting::default().test_url);
    assert_eq!(config.proxy_setting.test_timeout, NonZeroUsize::new(3000).unwrap());
    assert_eq!(config.proxy_setting.latency_threshold, LatencyThreshold::default());
    assert!(config.proxy_setting.auto_terminate_connections);

    drop(cfg_path);
}

#[test]
fn test_config_proxy_setting_custom() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
proxy-setting:
  test-url: "https://example.com/generate_204"
  test-timeout: 3000
  latency-threshold: "300,800"
  auto-terminate-connections: true
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();

    assert_eq!(config.proxy_setting.test_url, "https://example.com/generate_204".to_owned());
    assert_eq!(config.proxy_setting.test_timeout, NonZeroUsize::new(3000).unwrap());
    assert_eq!(config.proxy_setting.latency_threshold, LatencyThreshold { medium: 300, high: 800 });
    assert!(config.proxy_setting.auto_terminate_connections);

    drop(cfg_path);
}

#[test]
fn test_config_proxy_setting_invalid_threshold() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
proxy-setting:
  latency-threshold: "1000,500"
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let result = load(Some(cfg_path.0.clone()));
    assert!(result.is_err(), "expected error, got {:?}", result);

    let err_msg = format!("{:#}", result.unwrap_err());
    assert!(
        err_msg.contains("Threshold must satisfy medium < high"),
        "unexpected error: {}",
        err_msg
    );

    drop(cfg_path);
}

#[test]
fn test_config_proxy_setting_invalid_url() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
proxy-setting:
  test-url: "ftp://example.com"
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let result = load(Some(cfg_path.0.clone()));
    assert!(result.is_err(), "expected error, got {:?}", result);

    let err_msg = format!("{:#}", result.unwrap_err());
    assert!(
        err_msg.contains("URL must start with http:// or https://"),
        "unexpected error: {}",
        err_msg
    );

    drop(cfg_path);
}

#[test]
fn test_config_proxy_setting_invalid_timeout() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
proxy-setting:
  test-timeout: 0
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let result = load(Some(cfg_path.0.clone()));
    assert!(result.is_err(), "expected error, got {:?}", result);

    let err_msg = format!("{:#}", result.unwrap_err());
    assert!(
        err_msg.contains("invalid value: integer `0`, expected a nonzero usize"),
        "unexpected error: {}",
        err_msg
    );

    drop(cfg_path);
}

#[test]
fn test_config_proxy_setting_timeout_too_large() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
proxy-setting:
  test-timeout: 60001
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let result = load(Some(cfg_path.0.clone()));
    assert!(result.is_err(), "expected error, got {:?}", result);

    let err_msg = format!("{:#}", result.unwrap_err());
    assert!(
        err_msg.contains("Timeout must be between 1 and 60000 milliseconds"),
        "unexpected error: {}",
        err_msg
    );

    drop(cfg_path);
}

#[test]
fn test_config_ser_error() {
    let cfg_path = TempFile::new(temp_config_path());

    let partial_config = r#"
mihomo-api: "unix:"
"#;
    fs::write(&cfg_path.0, partial_config).unwrap();

    let result = load(Some(cfg_path.0.clone()));
    assert!(result.is_err(), "expected error, got {:?}", result);

    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("Fail to deserialize file"),
        "expected contains `Fail to deserialize file`, but got {}",
        err_msg
    );

    drop(cfg_path);
}

#[test]
fn test_config_ui_connections_sort_uses_visible_column_index() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    columns: ["Rule", "Host"]
    sort:
      field: "hOsT"
      dir: asc
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    let setting = ConnectionsSetting::try_from(connections).unwrap();

    assert_eq!(connections.columns, Some(vec!["Rule".to_owned(), "Host".to_owned()]));
    assert_eq!(connections.sort.as_ref().unwrap().field, "hOsT");

    assert_eq!(
        setting.columns.as_ref(),
        vec![
            connection_col_index("Alive"),
            connection_col_index("Rule"),
            connection_col_index("Host")
        ]
    );
    assert_eq!(setting.query_state.sort, Some(SortSpec { col: 2, dir: SortDir::Asc }));

    drop(cfg_path);
}

#[test]
fn test_config_ui_connections_columns_parse_case_insensitive() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    columns: ["hOsT", "Rule", "downrate"]
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    let setting = ConnectionsSetting::try_from(connections).unwrap();

    assert_eq!(
        setting.columns.as_ref(),
        vec![
            connection_col_index("Alive"),
            connection_col_index("Host"),
            connection_col_index("Rule"),
            connection_col_index("DownRate"),
        ]
    );

    drop(cfg_path);
}

#[test]
fn test_config_ui_connections_column_widths_parse_and_round_trip() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    columns: ["Rule"]
    column-widths:
      hOsT: 28
      process: 14
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    let setting = ConnectionsSetting::try_from(connections).unwrap();

    assert_eq!(setting.column_widths.get(&connection_col_index("Host")), Some(&28));
    assert_eq!(setting.column_widths.get(&connection_col_index("Process")), Some(&14));

    let serialized = ConnectionsUiConfig::try_from(&setting).unwrap();
    let widths = serialized.column_widths.as_ref().unwrap();
    assert_eq!(widths.get("Host").map(|width| width.get()), Some(28));
    assert_eq!(widths.get("Process").map(|width| width.get()), Some(14));

    drop(cfg_path);
}

#[test]
fn test_config_ui_connections_column_widths_invalid_values() {
    let cases = [
        ("column-widths: { Alive: 6 }", "`ui.connections.column-widths` keys must be one of"),
        ("column-widths: { Unknown: 10 }", "`ui.connections.column-widths` keys must be one of"),
        ("column-widths: { Host: 10, host: 11 }", "duplicate `ui.connections.column-widths` key"),
    ];

    for (widths, expected_error) in cases {
        let cfg_path = TempFile::new(temp_config_path());
        let custom_config = format!(
            r#"
mihomo-api: "http://localhost"
ui:
  connections:
    {widths}
"#
        );
        fs::write(&cfg_path.0, custom_config).unwrap();

        let err = load(Some(cfg_path.0.clone())).unwrap_err();
        assert!(format!("{err:#}").contains(expected_error), "unexpected error: {err:#}");

        drop(cfg_path);
    }
}

#[test]
fn test_config_ui_connections_column_width_rejects_zero() {
    let cfg_path = TempFile::new(temp_config_path());
    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    column-widths: { Host: 0 }
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let err = load(Some(cfg_path.0.clone())).unwrap_err();
    assert!(format!("{err:#}").contains("Fail to deserialize file"));

    drop(cfg_path);
}

#[test]
fn test_config_runtime_connections_sort_alive_is_ignored() {
    let setting = ConnectionsSetting {
        query_state: QueryState {
            pattern: None,
            sort: Some(SortSpec { col: 0, dir: SortDir::Asc }),
            max_cols: 2,
        },
        columns: vec![ALIVE_COLUMN_INDEX, connection_col_index("Host")].into(),
        column_widths: Default::default(),
        source_ip_alias: Default::default(),
    };

    let ui: ConnectionsUiConfig = (&setting).try_into().unwrap();

    assert_eq!(ui.columns.as_ref().unwrap(), &vec!["Host"]);
    assert!(ui.sort.is_none());
}

#[test]
fn test_config_ui_proxy_detail_sort_only() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  proxy-detail:
    sort:
      field: Latency
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    let ui = config.ui.as_ref().unwrap();
    let proxy_detail = ui.proxy_detail.as_ref().unwrap();
    let sort = proxy_detail.sort.as_ref().unwrap();

    assert_eq!(sort.field, ProxySortField::Latency);
    assert_eq!(sort.dir, SortDir::Asc);
    assert_eq!(proxy_detail.card_width, None);
    assert!(ui.connections.is_none());

    drop(cfg_path);
}

#[test]
fn test_config_ui_proxy_detail_card_width_minimum() {
    let cfg_path = TempFile::new(temp_config_path());
    for width in [0, 17] {
        fs::write(
            &cfg_path.0,
            format!(
                "mihomo-api: http://localhost\nui:\n  proxy-detail:\n    card-width: {width}\n"
            ),
        )
        .unwrap();
        let error = load(Some(cfg_path.0.clone())).unwrap_err();
        assert!(format!("{error:#}").contains("`ui.proxy-detail.card-width` must be at least 18"));
    }

    fs::write(
        &cfg_path.0,
        "mihomo-api: http://localhost\nui:\n  proxy-detail:\n    card-width: 18\n",
    )
    .unwrap();
    let config = load(Some(cfg_path.0.clone())).unwrap();
    assert_eq!(config.ui.as_ref().unwrap().proxy_detail.as_ref().unwrap().card_width, Some(18));
}

#[test]
fn test_config_ui_proxy_provider_detail_card_width_minimum() {
    let cfg_path = TempFile::new(temp_config_path());
    for width in [0, 17] {
        fs::write(
            &cfg_path.0,
            format!(
                "mihomo-api: http://localhost\nui:\n  proxy-provider-detail:\n    card-width: {width}\n"
            ),
        )
        .unwrap();
        let error = load(Some(cfg_path.0.clone())).unwrap_err();
        assert!(
            format!("{error:#}")
                .contains("`ui.proxy-provider-detail.card-width` must be at least 18")
        );
    }

    fs::write(
        &cfg_path.0,
        "mihomo-api: http://localhost\nui:\n  proxy-provider-detail:\n    card-width: 18\n",
    )
    .unwrap();
    let config = load(Some(cfg_path.0.clone())).unwrap();
    assert_eq!(
        config.ui.as_ref().unwrap().proxy_provider_detail.as_ref().unwrap().card_width,
        Some(18)
    );
}

#[test]
fn test_config_ui_connections_without_sort() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections: {}
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    let ui = config.ui.as_ref().unwrap();
    let connections = ui.connections.as_ref().unwrap();
    let setting = ConnectionsSetting::try_from(connections).unwrap();

    assert!(connections.sort.is_none());
    assert!(connections.columns.is_none());
    assert_eq!(setting.columns.as_ref(), DEFAULT_CONNECTION_COL_INDICES);
    assert!(ui.proxy_detail.is_none());

    drop(cfg_path);
}

#[test]
fn test_config_ui_connections_columns_invalid_values() {
    let cases = [
        (r#"columns: ["Alive", "Host"]"#, "`ui.connections.columns` values must be one of"),
        (r#"columns: ["Host", "Foo"]"#, "`ui.connections.columns` values must be one of"),
        (r#"columns: ["Host", "host"]"#, "duplicate `ui.connections.columns` value"),
        (r#"columns: []"#, "`ui.connections.columns` cannot be empty, must be one of"),
    ];

    for (columns, expected_error) in cases {
        let cfg_path = TempFile::new(temp_config_path());
        let custom_config = format!(
            r#"
mihomo-api: "http://localhost"
ui:
  connections:
    {columns}
"#
        );
        fs::write(&cfg_path.0, custom_config).unwrap();

        let result = load(Some(cfg_path.0.clone()));
        assert!(result.is_err(), "expected error for {columns}, got {:?}", result);

        let err_msg = format!("{:#}", result.unwrap_err());
        assert!(err_msg.contains(expected_error), "unexpected error: {}", err_msg);

        if columns.contains("Alive") {
            assert!(err_msg.contains("got \"Alive\""), "unexpected error: {}", err_msg);
            let allowed_values = err_msg
                .split("must be one of [")
                .nth(1)
                .and_then(|value| value.split(']').next())
                .unwrap_or_default();
            assert!(
                !allowed_values.contains("Alive"),
                "`Alive` should not be listed as an allowed configurable column: {}",
                err_msg
            );
        }
    }
}

#[test]
fn test_config_ui_connections_sort_hidden_by_columns_is_ignored() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  connections:
    columns: ["Host", "Rule"]
    sort:
      field: "DownRate"
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();
    let connections = config.ui.as_ref().unwrap().connections.as_ref().unwrap();
    let setting = ConnectionsSetting::try_from(connections).unwrap();

    assert!(setting.query_state.sort.is_none());

    drop(cfg_path);
}

#[test]
fn test_config_ui_connections_sort_invalid_field() {
    for field in ["foo", "Alive"] {
        let cfg_path = TempFile::new(temp_config_path());

        let custom_config = format!(
            r#"
mihomo-api: "http://localhost"
ui:
  connections:
    sort:
      field: "{field}"
"#
        );
        fs::write(&cfg_path.0, custom_config).unwrap();

        let result = load(Some(cfg_path.0.clone()));
        assert!(result.is_err(), "expected error for {field}, got {:?}", result);

        let err_msg = format!("{:#}", result.unwrap_err());
        assert!(
            err_msg.contains("`ui.connections.sort.field` must be one of"),
            "unexpected error: {}",
            err_msg
        );
        assert!(err_msg.contains(&format!("got \"{field}\"")), "unexpected error: {}", err_msg);
        assert!(err_msg.contains("Host"), "unexpected error: {}", err_msg);

        if field == "Alive" {
            let allowed_values = err_msg
                .split("must be one of [")
                .nth(1)
                .and_then(|value| value.split(']').next())
                .unwrap_or_default();
            assert!(
                !allowed_values.contains("Alive"),
                "`Alive` should not be listed as an allowed sort field: {}",
                err_msg
            );
        }
    }
}

#[test]
fn test_config_ui_startup_tab_defaults_to_overview() {
    for custom_config in [
        r#"
mihomo-api: "http://localhost"
"#,
        r#"
mihomo-api: "http://localhost"
ui:
  connections: {}
"#,
    ] {
        let cfg_path = TempFile::new(temp_config_path());
        fs::write(&cfg_path.0, custom_config).unwrap();

        let config = load(Some(cfg_path.0.clone())).unwrap();
        assert_eq!(config.startup_tab(), ComponentId::Overview);

        drop(cfg_path);
    }
}

#[test]
fn test_config_ui_startup_tab_accepts_tab_display_names() {
    let cases = [
        ("Overview", ComponentId::Overview),
        ("Connections", ComponentId::Connections),
        ("Proxies", ComponentId::Proxies),
        ("Logs", ComponentId::Logs),
        ("Rules", ComponentId::Rules),
        ("Config", ComponentId::Config),
        #[cfg(core_manage)]
        ("Manage", ComponentId::Manage),
        #[cfg(core_manage)]
        ("Mng", ComponentId::Manage),
        ("LOGS", ComponentId::Logs),
        ("View", ComponentId::Overview),
        ("Cfg", ComponentId::Config),
    ];

    for (startup_tab, expected) in cases {
        let cfg_path = TempFile::new(temp_config_path());
        let custom_config = format!(
            r#"
mihomo-api: "http://localhost"
ui:
  startup-tab: "{startup_tab}"
"#
        );
        fs::write(&cfg_path.0, custom_config).unwrap();

        let config = load(Some(cfg_path.0.clone())).unwrap();
        assert_eq!(config.startup_tab(), expected, "failed case {startup_tab:?}");

        drop(cfg_path);
    }
}

#[test]
fn test_config_ui_startup_tab_rejects_non_tab_values() {
    for startup_tab in [
        #[cfg(not(core_manage))]
        "Manage",
        #[cfg(not(core_manage))]
        "Mng",
        "filter",
        "Help",
        "nope",
        "proxy-providers",
        "",
        "ProxyProviders",
        "RuleProviders",
        "proxyproviders",
        "Pxy-Pr",
        "R-Pr",
    ] {
        let cfg_path = TempFile::new(temp_config_path());
        let custom_config = format!(
            r#"
mihomo-api: "http://localhost"
ui:
  startup-tab: "{startup_tab}"
"#
        );
        fs::write(&cfg_path.0, custom_config).unwrap();

        let result = load(Some(cfg_path.0.clone()));
        assert!(result.is_err(), "expected error for {startup_tab:?}, got {:?}", result);

        let err_msg = format!("{:#}", result.unwrap_err());
        assert!(
            err_msg.contains("`ui.startup-tab` must be one of"),
            "unexpected error: {}",
            err_msg
        );
        assert!(
            err_msg.contains(&format!("got \"{startup_tab}\"")),
            "unexpected error: {}",
            err_msg
        );
        assert!(err_msg.contains("Overview"), "unexpected error: {}", err_msg);

        let allowed_values = err_msg
            .split("must be one of [")
            .nth(1)
            .and_then(|value| value.split(']').next())
            .unwrap_or_default();
        assert!(
            !allowed_values.contains("Help") && !allowed_values.contains("filter"),
            "popup components should not be listed as allowed startup tabs: {}",
            err_msg
        );

        drop(cfg_path);
    }
}

#[test]
fn test_config_runtime_sidecar_ignores_startup_tab() {
    let cfg_path = TempFile::new(temp_config_path());
    let runtime_path = TempFile::new(runtime::runtime_path_for(&cfg_path.0));

    let custom_config = r#"
mihomo-api: "http://localhost"
ui:
  startup-tab: Logs
"#;
    let runtime_config = r#"
$schema-version: 2
ui:
  startup-tab: Config
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();
    fs::write(&runtime_path.0, runtime_config).unwrap();

    let mut config = load(Some(cfg_path.0.clone())).unwrap();
    config.try_apply_runtime();

    assert_eq!(config.startup_tab(), ComponentId::Logs);

    drop(runtime_path);
    drop(cfg_path);
}

#[test]
fn test_config_buffer_defaults_when_missing() {
    let cfg_path = TempFile::new(temp_config_path());

    let custom_config = r#"
mihomo-api: "http://localhost"
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();

    assert_eq!(config.buffer.connections.get(), 500);
    assert_eq!(config.buffer.logs.get(), 500);
    assert_eq!(config.buffer.overview.memory.get(), 100);
    assert_eq!(config.buffer.overview.traffic.get(), 100);

    drop(cfg_path);
}

#[test]
fn test_config_buffer_overview_partial_defaults() {
    let cfg_path = TempFile::new(temp_config_path());
    let buffer_default = BufferConfig::default();

    let custom_config = r#"
mihomo-api: "http://localhost"
buffer:
  overview:
    memory: 200
"#;
    fs::write(&cfg_path.0, custom_config).unwrap();

    let config = load(Some(cfg_path.0.clone())).unwrap();

    assert_eq!(config.buffer.overview.memory.get(), 200);
    assert_eq!(config.buffer.overview.traffic, buffer_default.overview.traffic);
    assert_eq!(config.buffer.connections, buffer_default.connections);
    assert_eq!(config.buffer.logs, buffer_default.logs);

    drop(cfg_path);
}

struct TempFile(PathBuf);

impl TempFile {
    fn new(path: PathBuf) -> Self {
        Self(path)
    }

    fn remove(&self) {
        if self.0.is_file() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        self.remove();
    }
}
