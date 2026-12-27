use super::Api;
use crate::config::{MihomoApiConfig, MihomoApiEndpoint, default_config};

pub(super) fn test_api(endpoint: MihomoApiEndpoint, secret: Option<&str>) -> Api {
    let config = crate::config::Config {
        mihomo: MihomoApiConfig { endpoint, secret: secret.map(str::to_owned) },
        ..default_config().unwrap()
    };
    Api::new(&config).unwrap()
}
