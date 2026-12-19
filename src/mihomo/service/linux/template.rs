use crate::mihomo::MihomoPaths;

pub const MANAGED_BY: &str = "managed by mihomo-tui";

pub fn render(paths: &MihomoPaths) -> String {
    format!(
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/templates/service/mihomo.service.tpl")),
        managed_by = MANAGED_BY,
        core_path = quote_token(&paths.core_path.to_string_lossy()),
        data_dir = quote_token(&paths.data_dir.to_string_lossy()),
        config_path = quote_token(&paths.config_path.to_string_lossy()),
    )
}

/// Quotes one `ExecStart` token with systemd's rules.
fn quote_token(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            // systemd expands `$VAR` and `%i` in command lines.
            '$' => quoted.push_str("$$"),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::quote_token;

    #[test]
    fn systemd_special_characters_are_escaped() {
        assert_eq!(quote_token("/opt/my core"), "\"/opt/my core\"");
        assert_eq!(quote_token("a\\b"), "\"a\\\\b\"");
        assert_eq!(quote_token("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_token("$HOME%i"), "\"$$HOME%%i\"");
    }
}
