//! Aligning the managed configuration with the configured Mihomo API endpoint.
//!
//! `inject` writes the endpoint into a composed Profile so the Core the TUI starts exposes
//! `mihomo-api`; `check` inspects the file Mihomo runs with. Neither can prove that the process
//! listening on `mihomo-api` is the managed Core: `manage.*` and `mihomo-api` are independent.

use std::fs;
use std::io::Read;
use std::net::Ipv4Addr;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use url::{Host, Url};
use yaml_serde::{Mapping, Value};

use super::paths::normalize_path;
use crate::config::{MihomoApiConfig, MihomoApiEndpoint};
use crate::mihomo::MihomoPaths;

/// Inserts the API controller matching `api.endpoint` into a composed Profile.
///
/// Other `external-controller*` keys from the Profile are left untouched: the TUI only
/// guarantees that the Core exposes `mihomo-api`, and the user is responsible for any other
/// listeners. This does not prove that the process listening on `mihomo-api` is the managed
/// Core; `manage.*` and `mihomo-api` are independent by design.
pub fn inject(mut config: Mapping, api: &MihomoApiConfig) -> Result<Mapping> {
    match &api.endpoint {
        MihomoApiEndpoint::Http(url) => {
            inject_http(&mut config, url, non_empty(api.secret.as_deref()))?;
        }
        MihomoApiEndpoint::UnixSocket(path) => {
            profile_field(&config, "external-controller-unix")?;
            config.insert(
                "external-controller-unix".into(),
                path.to_string_lossy().into_owned().into(),
            );
        }
        MihomoApiEndpoint::WindowsNamedPipe(pipe) => {
            profile_field(&config, "external-controller-pipe")?;
            config.insert("external-controller-pipe".into(), pipe.as_str().into());
        }
    }
    Ok(config)
}

/// A Profile can keep a wildcard HTTP or HTTPS listener even when the TUI uses loopback.
pub fn has_unprotected_wildcard(config: &Mapping) -> bool {
    if let Some(secret) = config.get("secret")
        && !secret.is_null()
        && secret.as_str() != Some("")
    {
        return false;
    }
    ["external-controller", "external-controller-tls"].into_iter().any(|key| {
        config
            .get(key)
            .and_then(Value::as_str)
            .and_then(Listener::parse)
            .is_some_and(|listener| listener.is_wildcard())
    })
}

/// Validate only fields used by the selected endpoint. Never include their contents in errors.
fn profile_field<'a>(config: &'a Mapping, key: &str) -> Result<Option<&'a str>> {
    Option::<&str>::deserialize(config.get(key).unwrap_or(&Value::Null))
        .map_err(|_| anyhow::anyhow!("Invalid Profile field `{key}`: expected a string or null"))
}

fn inject_http(config: &mut Mapping, url: &Url, secret: Option<&str>) -> Result<()> {
    let (api_host, port) = parse_http_endpoint(url).map_err(anyhow::Error::msg)?;
    let original = profile_field(config, "external-controller")?;
    let profile_secret = profile_field(config, "secret")?;
    if secret.is_none() && non_empty(profile_secret).is_some() {
        bail!(
            "The Profile sets a `secret`, but `mihomo-secret` is not configured. \
             Set `mihomo-secret` in the TUI configuration to override the Profile secret."
        );
    }

    let address = match original.and_then(Listener::parse) {
        Some(listener) if listener.matches(&api_host) => format!("{}:{port}", listener.raw_host),
        _ if matches!(api_host, Host::Domain(name) if name != "localhost") => bail!(
            "Mihomo cannot bind `external-controller` to {:?}. \
             Use an IP address or localhost for `mihomo-api`.",
            api_host.to_string()
        ),
        _ => format!("{api_host}:{port}"),
    };
    config.insert("external-controller".into(), address.into());
    if let Some(secret) = secret {
        config.insert("secret".into(), secret.into());
    }
    Ok(())
}

/// Read and parse failures are warnings too: the check never blocks a start.
pub fn check(api: &MihomoApiConfig, paths: &MihomoPaths) -> Option<String> {
    let path = &paths.config_path;
    let result =
        fs::File::open(path).with_context(|| format!("Could not read {path:?}")).and_then(|file| {
            check_config(file, api, &paths.data_dir)
                .with_context(|| format!("Could not parse {path:?}"))
        });
    result.unwrap_or_else(|error| Some(format!("{error:#}; skipping the API endpoint check")))
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct HttpController {
    external_controller: Option<String>,
    secret: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct UnixController {
    external_controller_unix: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct PipeController {
    external_controller_pipe: Option<String>,
}

/// Deserialize just the listener used by the TUI. Mihomo validates the full file during Apply.
fn check_config(
    reader: impl Read,
    api: &MihomoApiConfig,
    data_dir: &Path,
) -> Result<Option<String>> {
    Ok(match &api.endpoint {
        MihomoApiEndpoint::Http(url) => {
            check_http(yaml_serde::from_reader(reader)?, url, api.secret.as_deref())
        }
        MihomoApiEndpoint::UnixSocket(path) => {
            let controller: UnixController = yaml_serde::from_reader(reader)?;
            check_unix(controller.external_controller_unix.as_deref(), path, data_dir)
        }
        MihomoApiEndpoint::WindowsNamedPipe(pipe) => {
            let controller: PipeController = yaml_serde::from_reader(reader)?;
            check_pipe(controller.external_controller_pipe.as_deref(), pipe)
        }
    })
}

fn check_http(controller: HttpController, url: &Url, secret: Option<&str>) -> Option<String> {
    let (api_host, api_port) = match parse_http_endpoint(url) {
        Ok(host_port) => host_port,
        Err(message) => return Some(message),
    };
    let Some(raw) = non_empty(controller.external_controller.as_deref()) else {
        return missing_controller("external-controller");
    };
    let Some(listener) = Listener::parse(raw) else {
        return Some(format!(
            "Invalid `external-controller` {raw:?}. Expected host:port with an IP address, \
             localhost, or an empty host."
        ));
    };
    if listener.port != api_port {
        return mismatch(format!(
            "The managed configuration exposes port {}, but `mihomo-api` uses {api_port}",
            listener.port
        ));
    }
    if !listener.matches(&api_host) {
        return mismatch(format!(
            "The managed configuration binds {:?}, but `mihomo-api` uses {:?}",
            listener.raw_host,
            api_host.to_string()
        ));
    }
    if let Some(config_secret) = non_empty(controller.secret.as_deref())
        && config_secret != secret.unwrap_or("")
    {
        return mismatch(
            "The managed configuration `secret` differs from `mihomo-secret`".to_owned(),
        );
    }
    None
}

fn check_unix(socket: Option<&str>, api_path: &Path, data_dir: &Path) -> Option<String> {
    let Some(raw) = non_empty(socket) else {
        return missing_controller("external-controller-unix");
    };
    let config_path = data_dir.join(raw);
    if normalize_path(&config_path) != normalize_path(api_path) {
        return mismatch(format!(
            "The managed configuration exposes {:?}, but `mihomo-api` uses {:?}",
            config_path, api_path
        ));
    }
    None
}

fn check_pipe(pipe: Option<&str>, api_pipe: &str) -> Option<String> {
    match non_empty(pipe) {
        Some(pipe) if pipe == api_pipe => None,
        Some(pipe) => mismatch(format!(
            "The managed configuration exposes {pipe:?}, but `mihomo-api` uses {api_pipe:?}"
        )),
        None => missing_controller("external-controller-pipe"),
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

fn missing_controller(key: &str) -> Option<String> {
    mismatch(format!("The managed configuration does not set `{key}`"))
}

fn mismatch(message: String) -> Option<String> {
    Some(format!(
        "{message}. The TUI may not reach the managed Core; apply a Profile or align the \
         configuration."
    ))
}

/// Validates `url` as the controller of a managed Core and returns its host and port.
///
/// `https` cannot be expressed as `external-controller`, and neither can a URL with a path.
fn parse_http_endpoint(url: &Url) -> Result<(Host<&str>, u16), String> {
    if url.scheme() != "http" {
        return Err(format!(
            "managed mode does not support {}; use http or a unix socket",
            url.scheme()
        ));
    }
    if url.path() != "/" && !url.path().is_empty() {
        return Err(format!("`mihomo-api` must not include a path; got {:?}", url.path()));
    }
    let host = url.host().ok_or_else(|| "`mihomo-api` must include a host".to_owned())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "`mihomo-api` must include a valid port".to_owned())?;
    Ok((host, port))
}

/// Keep the original spelling for Profile updates and compare IP addresses by value.
struct Listener<'a> {
    raw_host: &'a str,
    host: Host<&'a str>,
    port: u16,
}

impl<'a> Listener<'a> {
    fn parse(value: &'a str) -> Option<Self> {
        let (raw_host, port) = value.rsplit_once(':')?;
        let host = match raw_host {
            "" | "localhost" => Host::Domain(raw_host),
            host if host.starts_with('[') => {
                Host::Ipv6(host.strip_prefix('[')?.strip_suffix(']')?.parse().ok()?)
            }
            host => Host::Ipv4(host.parse().ok()?),
        };
        Some(Self { raw_host, host, port: port.parse().ok()? })
    }

    fn is_wildcard(&self) -> bool {
        match self.host {
            Host::Domain(name) => name.is_empty(),
            Host::Ipv4(ip) => ip.is_unspecified(),
            Host::Ipv6(ip) => ip.is_unspecified(),
        }
    }

    fn matches(&self, api: &Host<&str>) -> bool {
        if self.is_wildcard() {
            // Only the IPv4 wildcard excludes IPv6 clients.
            return !matches!((&self.host, api), (Host::Ipv4(_), Host::Ipv6(_)));
        }
        match self.host {
            // Mihomo resolves a literal localhost listener to IPv4.
            Host::Domain("localhost") => {
                matches!(api, Host::Domain("localhost") | Host::Ipv4(Ipv4Addr::LOCALHOST))
            }
            _ => &self.host == api,
        }
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    const HTTP: &str = "http://127.0.0.1:9090";

    fn api(endpoint: &str, secret: Option<&str>) -> MihomoApiConfig {
        MihomoApiConfig {
            endpoint: endpoint.parse().expect("valid test endpoint"),
            secret: secret.map(str::to_owned),
        }
    }

    fn config(yaml: &str) -> Mapping {
        yaml_serde::from_str(yaml).expect("valid test YAML")
    }

    fn test_paths(dir: &TempDir) -> MihomoPaths {
        MihomoPaths {
            core_path: dir.path().join("mihomo"),
            data_dir: dir.path().to_owned(),
            config_path: dir.path().join("config.yaml"),
        }
    }

    fn check_yaml(yaml: &str, api: &MihomoApiConfig) -> Option<String> {
        check_config(yaml.as_bytes(), api, Path::new("/etc/mihomo")).unwrap()
    }

    #[test]
    fn only_wildcard_controllers_without_a_secret_warn() {
        for yaml in [
            "external-controller: 0.0.0.0:9090",
            "external-controller: ':9090'\nsecret: ''",
            "external-controller: '[::]:9090'\nsecret: null",
            "external-controller: localhost:9090\nexternal-controller-tls: '[::]:9443'",
        ] {
            assert!(has_unprotected_wildcard(&config(yaml)), "{yaml}");
        }
        for yaml in [
            "external-controller: localhost:9090",
            "external-controller: '[::1]:9090'",
            "external-controller: 192.168.1.1:9090",
            "external-controller-tls: 0.0.0.0:9443\nsecret: test",
            "external-controller-unix: /run/mihomo.sock",
            "external-controller-pipe: mihomo",
        ] {
            assert!(!has_unprotected_wildcard(&config(yaml)), "{yaml}");
        }
    }

    #[test]
    fn inject_http_preserves_compatible_hosts_and_replaces_invalid_ones() -> Result<()> {
        let cases = [
            ("0.0.0.0:8080", "0.0.0.0:9090"),
            (":8080", ":9090"),
            ("[::]:8080", "[::]:9090"),
            ("localhost:8080", "localhost:9090"),
            ("example.com:8080", "127.0.0.1:9090"),
            ("LOCALHOST:8080", "127.0.0.1:9090"),
            ("[0.0.0.0:8080", "127.0.0.1:9090"),
            ("192.168.1.1:8080", "127.0.0.1:9090"),
            ("invalid", "127.0.0.1:9090"),
        ];
        let api = api(HTTP, None);
        for (original, expected) in cases {
            let profile = config(&format!("external-controller: '{original}'"));
            let updated = inject(profile, &api)?;
            assert_eq!(updated["external-controller"], expected, "{original}");
            assert_eq!(check_yaml(&yaml_serde::to_string(&updated)?, &api), None, "{original}");
        }
        Ok(())
    }

    #[test]
    fn inject_http_adds_missing_listener() -> Result<()> {
        let cases = [
            (HTTP, "127.0.0.1:9090"),
            ("http://localhost", "localhost:80"),
            ("http://[::1]:9090", "[::1]:9090"),
        ];
        for (url, expected) in cases {
            let updated = inject(config("mixed-port: 7890"), &api(url, None))?;
            let expected = config(&format!("mixed-port: 7890\nexternal-controller: '{expected}'"));
            assert_eq!(updated, expected, "{url}");
        }
        Ok(())
    }

    #[test]
    fn inject_http_overrides_secret_and_preserves_other_listeners() -> Result<()> {
        let profile = config(
            "external-controller: 0.0.0.0:9090\n\
             external-controller-tls: 0.0.0.0:9443\n\
             external-controller-unix: /run/old.sock\n\
             secret: old",
        );
        let updated = inject(profile, &api(HTTP, Some("new")))?;
        assert_eq!(updated["external-controller"], "0.0.0.0:9090");
        assert_eq!(updated["external-controller-tls"], "0.0.0.0:9443");
        assert_eq!(updated["external-controller-unix"], "/run/old.sock");
        assert_eq!(updated["secret"], "new");
        Ok(())
    }

    #[test]
    fn inject_http_refuses_to_drop_or_disclose_profile_secret() {
        for secret in [None, Some("")] {
            let error = inject(config("secret: keep-me"), &api(HTTP, secret)).unwrap_err();
            assert!(error.to_string().contains("mihomo-secret"), "{secret:?}: {error:#}");
            assert!(!error.to_string().contains("keep-me"), "{secret:?}");
        }
    }

    #[test]
    fn http_domain_can_be_a_client_host_but_not_a_listener() -> Result<()> {
        let api = api("http://example.com:9090", None);
        let yaml = "external-controller: example.com:9090";
        assert!(
            check_yaml(yaml, &api).is_some_and(|w| w.contains("Invalid `external-controller`"))
        );
        assert!(inject(config(yaml), &api).is_err());
        assert!(inject(Mapping::new(), &api).is_err());

        let updated = inject(config("external-controller: 0.0.0.0:8080"), &api)?;
        assert_eq!(updated["external-controller"], "0.0.0.0:9090");
        assert_eq!(check_yaml(&yaml_serde::to_string(&updated)?, &api), None);
        Ok(())
    }

    #[test]
    fn check_http_accepts_compatible_listeners() {
        let ipv4 = api(HTTP, Some("correct"));
        for host in ["127.0.0.1", "localhost", "0.0.0.0", "", "[::]"] {
            let yaml = format!("external-controller: '{host}:9090'\nsecret: correct");
            assert_eq!(check_yaml(&yaml, &ipv4), None, "host={host:?}");
        }

        // `0.0.0.0` binds IPv4 only, while `::` and an empty host bind dual-stack.
        let ipv6 = api("http://[::1]:9090", Some("correct"));
        for host in ["", "[::]"] {
            let yaml = format!("external-controller: '{host}:9090'\nsecret: correct");
            assert_eq!(check_yaml(&yaml, &ipv6), None, "host={host:?}");
        }
    }

    #[test]
    fn check_http_reports_the_mismatched_field() {
        let cases = [
            ("mixed-port: 7890", HTTP, "does not set `external-controller`"),
            ("external-controller: localhost:9090", "http://[::1]:9090", "binds"),
            ("external-controller: 0.0.0.0:9090", "http://[::1]:9090", "binds"),
            ("external-controller: 127.0.0.1:9090", "http://127.0.0.1:9091", "exposes port 9090"),
            ("external-controller: 127.0.0.1:9090\nsecret: other", HTTP, "`secret` differs"),
        ];
        for (yaml, url, expected) in cases {
            let warning = check_yaml(yaml, &api(url, Some("correct"))).unwrap_or_default();
            assert!(warning.contains(expected), "{yaml:?}, {url}: {warning:?}");
        }
    }

    #[test]
    fn check_http_configuration_errors_do_not_suggest_applying_a_profile() {
        let cases = [
            ("https://127.0.0.1:9090", "does not support https"),
            ("http://127.0.0.1:9090/api", "must not include a path"),
        ];
        for (url, expected) in cases {
            let warning = check_yaml("external-controller: 127.0.0.1:9090", &api(url, None))
                .unwrap_or_default();
            assert!(warning.contains(expected), "{url}: {warning:?}");
            assert!(!warning.contains("apply a Profile"), "{url}: {warning}");
        }
    }

    #[test]
    fn inject_unix_uses_the_absolute_path_and_preserves_the_secret() -> Result<()> {
        let api = api("unix:/run/user/1000/core.sock", Some("unused"));
        let updated = inject(config("secret: old"), &api)?;
        assert_eq!(updated["external-controller-unix"], "/run/user/1000/core.sock");
        assert_eq!(updated["secret"], "old");
        Ok(())
    }

    #[test]
    fn check_unix_resolves_relative_paths_against_the_data_dir() -> Result<()> {
        let api = api("unix:/run/mihomo/core.sock", None);
        let cases = [
            ("core.sock", true),
            ("sub/../core.sock", true),
            ("/run/mihomo/core.sock", true),
            ("/run/other.sock", false),
        ];
        for (socket, matches) in cases {
            let yaml = format!("external-controller-unix: {socket}");
            let warning = check_config(yaml.as_bytes(), &api, Path::new("/run/mihomo"))?;
            assert_eq!(warning.is_none(), matches, "{socket}: {warning:?}");
        }
        Ok(())
    }

    #[test]
    fn inject_named_pipe_preserves_the_exact_name() -> Result<()> {
        let pipe = r"\\.\pipe\mihomo";
        let updated = inject(Mapping::new(), &api(pipe, None))?;
        assert_eq!(updated["external-controller-pipe"], pipe);
        Ok(())
    }

    #[test]
    fn check_named_pipe_requires_an_exact_match() {
        let yaml = r"external-controller-pipe: \\.\pipe\mihomo";
        assert_eq!(check_yaml(yaml, &api(r"\\.\pipe\mihomo", None)), None);
        assert!(check_yaml(yaml, &api(r"\\.\pipe\other", None)).is_some());
    }

    #[test]
    fn check_reads_valid_files_and_only_warns_on_read_or_parse_failure() -> Result<()> {
        let dir = TempDir::new()?;
        let paths = test_paths(&dir);
        let api = api(HTTP, None);
        assert!(check(&api, &paths).is_some_and(|w| w.contains("Could not read")));
        fs::write(&paths.config_path, "external-controller: 127.0.0.1:9090")?;
        assert_eq!(check(&api, &paths), None);
        fs::write(&paths.config_path, "external-controller: [")?;
        assert!(check(&api, &paths).is_some_and(|w| w.contains("Could not parse")));
        Ok(())
    }

    #[test]
    fn unix_only_checks_its_own_field_and_leaves_the_rest_untouched() -> Result<()> {
        let api = api("unix:/run/core.sock", None);
        let original =
            config("external-controller: [other]\nexternal-controller-pipe: {}\nsecret: 1234");
        let mut updated = inject(original.clone(), &api)?;
        assert_eq!(check_yaml(&yaml_serde::to_string(&updated)?, &api), None);
        assert_eq!(updated.remove("external-controller-unix"), Some("/run/core.sock".into()));
        assert_eq!(updated, original);
        Ok(())
    }

    #[test]
    fn injection_rejects_invalid_selected_fields_without_exposing_values() {
        for (endpoint, key) in [
            (HTTP, "external-controller"),
            (HTTP, "secret"),
            ("unix:/run/core.sock", "external-controller-unix"),
            (r"\\.\pipe\mihomo", "external-controller-pipe"),
        ] {
            let profile = config(&format!("{key}: [keep-me]"));
            let error = inject(profile, &api(endpoint, Some("new"))).unwrap_err();
            assert!(error.to_string().contains(key));
            assert!(!format!("{error:#}").contains("keep-me"));
        }
    }

    #[test]
    fn equivalent_ipv6_spellings_and_wildcards_keep_the_original_host() -> Result<()> {
        for (endpoint, host) in [
            ("http://[::1]:9090", "[0:0:0:0:0:0:0:1]"),
            ("http://[::1]:9090", "[0:0:0:0:0:0:0:0]"),
            (HTTP, "[0:0:0:0:0:0:0:0]"),
        ] {
            let api = api(endpoint, None);
            let yaml = format!("external-controller: '{host}:8080'");
            let updated = inject(config(&yaml), &api)?;
            assert_eq!(updated["external-controller"], format!("{host}:9090"));
            assert_eq!(check_yaml(&yaml_serde::to_string(&updated)?, &api), None);
        }
        Ok(())
    }

    #[test]
    fn missing_and_empty_listeners_warn_once() {
        for (endpoint, key) in [
            (HTTP, "external-controller"),
            ("unix:/run/core.sock", "external-controller-unix"),
            (r"\\.\pipe\mihomo", "external-controller-pipe"),
        ] {
            for yaml in ["{}".to_owned(), format!("{key}: ''")] {
                let warning = check_yaml(&yaml, &api(endpoint, None)).unwrap();
                assert!(warning.contains(&format!("does not set `{key}`")));
                assert_eq!(warning.matches("may not reach").count(), 1);
            }
        }
    }
}
