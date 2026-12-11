use super::TuiOptions;
use crate::{api, app, config, i18n, logging};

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

    let api = api::Api::new(&loaded_config)?;
    let mut app = app::App::new(loaded_config.config, loaded_config.runtime_path, api)?;
    if let Err(error) = app.run().await {
        tracing::error!(error = ?error, "App exited with an error");
        return Err(error);
    }

    Ok(())
}
