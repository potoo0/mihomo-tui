use std::time::Duration;

use anyhow::anyhow;
use tokio::time::timeout;

use super::TuiOptions;
use crate::app::message::AppMessage;
use crate::config::MihomoApiEndpoint;
use crate::{api, app, config, i18n, logging};

/// How long `GET /version` may take before the Core counts as unreachable.
const STARTUP_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) async fn run(options: TuiOptions) -> anyhow::Result<()> {
    let mut loaded_config = config::load(options.config)?;
    if let Some(enabled) = options.runtime_config {
        loaded_config.config.runtime_config = enabled;
    }

    logging::init(&loaded_config)?;
    loaded_config.try_apply_runtime();
    i18n::set_language(loaded_config.ui.as_ref().and_then(|ui| ui.language).unwrap_or_default());
    tracing::info!(
        config_path = %loaded_config.config_path.display(),
        runtime_path = %loaded_config.runtime_path.display(),
        "Loaded app configuration"
    );
    warn_api_exposure(&loaded_config);

    let api = api::Api::new(&loaded_config)?;
    let startup_notice = probe_core(&api, &loaded_config.config).await?;
    let mut app = app::App::new(loaded_config, api)?;
    if let Err(error) = app.run(startup_notice).await {
        tracing::error!(error = ?error, "App exited with an error");
        return Err(error);
    }

    Ok(())
}

/// Warns once at startup when `mihomo-api` is an HTTP endpoint beyond loopback.
///
/// The endpoint comes from the TUI configuration, so this does not depend on a Core being
/// managed or running; a start or restart must not repeat it.
fn warn_api_exposure(config: &config::Config) {
    let MihomoApiEndpoint::Http(url) = &config.mihomo.endpoint else {
        return;
    };
    if !url.host_str().is_some_and(crate::utils::net::is_loopback_address) {
        tracing::warn!(
            endpoint = %url,
            "The Mihomo API is not loopback; the Core is exposed to the network"
        );
    }
}

/// Checks that the Core answers before the terminal is taken over.
///
/// Without `manage` the TUI is only a client of a running Core, so an unreachable Core is
/// fatal. With `manage` the TUI also starts and configures the Core, so it opens anyway and
/// explains the state in a message box.
async fn probe_core(api: &api::Api, config: &config::Config) -> anyhow::Result<Option<AppMessage>> {
    let endpoint = &config.mihomo.endpoint;
    let error = match timeout(STARTUP_PROBE_TIMEOUT, api.get_version()).await {
        Ok(Ok(_)) => return Ok(None),
        Ok(Err(error)) => error,
        Err(_) => anyhow!("no answer within {STARTUP_PROBE_TIMEOUT:?}"),
    };
    let managed = cfg_select! {
        core_manage => config.manage.is_some(),
        _ => false,
    };
    if !managed {
        return Err(error.context(format!("`mihomo-api` ({endpoint}) is unavailable, exiting")));
    }
    Ok(Some(
        (
            "titles.core_unreachable",
            format!(
                "{}\n{}\n\n{:?}",
                rust_i18n::t!("startup.core_unreachable", endpoint = endpoint.to_string(),),
                rust_i18n::t!("startup.core_unreachable_hint"),
                error,
            ),
        )
            .into(),
    ))
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use super::*;
    #[cfg(core_manage)]
    use crate::config::ManageConfig;
    use crate::config::default_config;
    #[cfg(core_manage)]
    use crate::mihomo::{DirectConfig, MihomoPaths};

    async fn unreachable_config() -> Result<config::Config> {
        // Bind and release a loopback port so the connection is refused immediately instead
        // of depending on an environment-specific timeout.
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        drop(listener);
        let mut config = default_config()?;
        config.mihomo.endpoint = format!("http://{address}").parse()?;
        Ok(config)
    }

    #[tokio::test]
    async fn an_unreachable_core_is_fatal_without_manage() -> Result<()> {
        let config = unreachable_config().await?;
        let error = probe_core(&api::Api::new(&config)?, &config).await.unwrap_err();
        assert!(
            error.to_string().starts_with(&format!(
                "`mihomo-api` ({}) is unavailable, exiting",
                config.mihomo.endpoint
            )),
            "{error:#}"
        );
        Ok(())
    }

    #[cfg(core_manage)]
    #[tokio::test]
    async fn an_unreachable_core_is_explained_with_manage() -> Result<()> {
        let mut config = unreachable_config().await?;
        config.manage = Some(ManageConfig::Direct(DirectConfig {
            paths: MihomoPaths {
                core_path: "/usr/bin/mihomo".into(),
                data_dir: "/etc/mihomo".into(),
                config_path: "/etc/mihomo/config.yaml".into(),
            },
            log_max_archives: 8,
        }));
        let notice =
            probe_core(&api::Api::new(&config)?, &config).await?.expect("a startup notice");
        assert_eq!(notice.title, "titles.core_unreachable");
        // Guidance comes first; the diagnostic chain follows on its own lines.
        let endpoint = config.mihomo.endpoint.to_string();
        let mut lines = notice.message.lines();
        assert!(lines.next().is_some_and(|line| line.contains(&endpoint)));
        assert!(lines.next().is_some_and(|line| line.contains("Manage")));
        assert!(notice.message.contains("\n\nCaused by:\n"), "{}", notice.message);
        Ok(())
    }

    #[tokio::test]
    async fn a_reachable_core_needs_no_notice() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut config = default_config()?;
        config.mihomo.endpoint = format!("http://{}", listener.local_addr()?).parse()?;
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await?;
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await?);
            }
            assert!(request.starts_with(b"GET /version "));
            let body = r#"{"meta":true,"version":"v0"}"#;
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await?;
            Ok::<_, std::io::Error>(())
        });
        assert!(probe_core(&api::Api::new(&config)?, &config).await?.is_none());
        server.await??;
        Ok(())
    }
}
