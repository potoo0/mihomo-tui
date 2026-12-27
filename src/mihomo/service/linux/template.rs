use crate::mihomo::MihomoPaths;

pub const MANAGED_BY: &str = "managed by mihomo-tui";

pub fn render(paths: &MihomoPaths) -> String {
    format!(
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/templates/service/mihomo.service.tpl")),
        managed_by = MANAGED_BY,
        core_path = quote(&paths.core_path.to_string_lossy(), QuoteContext::ExecStart),
        data_dir = quote(&paths.data_dir.to_string_lossy(), QuoteContext::ExecStart),
        config_path = quote(&paths.config_path.to_string_lossy(), QuoteContext::ExecStart),
        safe_paths = quote(&paths.config_directory().to_string_lossy(), QuoteContext::Environment),
    )
}

enum QuoteContext {
    ExecStart,
    Environment,
}

/// Both directives expand systemd specifiers. Only ExecStart expands dollar signs.
fn quote(value: &str, context: QuoteContext) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '$' if matches!(context, QuoteContext::ExecStart) => quoted.push_str("$$"),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::{QuoteContext, quote, render};
    use crate::mihomo::MihomoPaths;

    fn paths() -> MihomoPaths {
        MihomoPaths {
            core_path: "/usr/bin/mihomo".into(),
            data_dir: "/var/lib/mihomo".into(),
            config_path: "/etc/mihomo/config.yaml".into(),
        }
    }

    #[test]
    fn rendered_unit_includes_description_and_paths() {
        let unit = render(&paths());
        assert!(unit.contains(
            "[Unit]\nDescription=mihomo Daemon, Another Clash Kernel. (managed by mihomo-tui)\n"
        ));
        assert!(unit.contains("[Install]\nWantedBy=multi-user.target\n"));
        assert!(
            unit.contains(
                "ExecStart=\"/usr/bin/mihomo\" -d \"/var/lib/mihomo\" -f \"/etc/mihomo/config.yaml\"\n"
            ),
            "{unit}"
        );
    }

    #[test]
    fn literal_specifiers_in_the_config_directory_are_escaped_in_both_directives() {
        let unit =
            render(&MihomoPaths { config_path: "/etc/my %i/$HOME/config.yaml".into(), ..paths() });
        assert!(unit.contains(r#"Environment=SAFE_PATHS="/etc/my %%i/$HOME""#), "{unit}");
        assert!(unit.contains(r#"-f "/etc/my %%i/$$HOME/config.yaml""#), "{unit}");
    }

    #[test]
    fn the_unit_reloads_a_configuration_outside_the_data_directory() {
        let unit = render(&paths());
        assert!(unit.contains("Environment=SAFE_PATHS=\"/etc/mihomo\"\n"), "{unit}");
    }

    #[test]
    fn systemd_special_characters_are_escaped() {
        assert_eq!(quote("/opt/my core", QuoteContext::ExecStart), "\"/opt/my core\"");
        assert_eq!(quote("a\\b", QuoteContext::ExecStart), "\"a\\\\b\"");
        assert_eq!(quote("a\"b", QuoteContext::ExecStart), "\"a\\\"b\"");
        assert_eq!(quote("$HOME%i", QuoteContext::ExecStart), "\"$$HOME%%i\"");
        assert_eq!(quote("$HOME%i", QuoteContext::Environment), "\"$HOME%%i\"");
        assert_eq!(quote("a\\\"b", QuoteContext::Environment), "\"a\\\\\\\"b\"");
    }
}
