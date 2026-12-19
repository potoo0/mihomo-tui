//! Splitting a command line that carries a program and its arguments in one string.

/// Splits a command line into words: whitespace separates them, `'…'` is taken literally,
/// `"…"` keeps its whitespace, and `\` escapes the next character.
///
/// Use it for values such as `$EDITOR` (`code --wait`) that contain a whole command line.
pub fn split_command(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut has_token = false;
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        match character {
            '\'' => {
                has_token = true;
                for character in characters.by_ref() {
                    if character == '\'' {
                        break;
                    }
                    token.push(character);
                }
            }
            '"' => {
                has_token = true;
                while let Some(character) = characters.next() {
                    match character {
                        '\\' => {
                            if let Some(escaped) = characters.next() {
                                token.push(escaped);
                            }
                        }
                        '"' => break,
                        _ => token.push(character),
                    }
                }
            }
            character if character.is_whitespace() => {
                if has_token {
                    tokens.push(std::mem::take(&mut token));
                    has_token = false;
                }
            }
            '\\' => {
                if let Some(escaped) = characters.next() {
                    token.push(escaped);
                }
                has_token = true;
            }
            _ => {
                token.push(character);
                has_token = true;
            }
        }
    }
    if has_token {
        tokens.push(token);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::split_command;

    #[test]
    fn quoted_arguments_keep_spaces() {
        assert_eq!(
            split_command("/usr/bin/mihomo -d '/etc/my mihomo' -f=\"/etc/my mihomo/config.yaml\""),
            vec![
                "/usr/bin/mihomo".to_owned(),
                "-d".to_owned(),
                "/etc/my mihomo".to_owned(),
                "-f=/etc/my mihomo/config.yaml".to_owned(),
            ]
        );
    }

    #[test]
    fn editor_commands_split_into_the_program_and_its_arguments() {
        assert_eq!(split_command("code --wait"), ["code", "--wait"]);
        assert_eq!(split_command("nvim -u 'NONE'"), ["nvim", "-u", "NONE"]);
        assert_eq!(split_command("\"my editor\" -w"), ["my editor", "-w"]);
        assert_eq!(split_command("   "), Vec::<String>::new());
    }
}
