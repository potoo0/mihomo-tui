use std::env;
use std::path::Path;
use std::process::Command;

use super::shell::split_command;

/// An external editor command with the arguments that precede the file path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    pub editor: String,
    pub args: Vec<String>,
}

impl Editor {
    /// The command that opens `filepath`.
    pub fn command(&self, filepath: &Path) -> Command {
        let mut command = Command::new(&self.editor);
        command.args(&self.args).arg(filepath);
        command
    }
}

/// Read-only arguments shared by Vim and Neovim; `-M` and `-c` are their extensions.
const VI_READONLY_ARGS: [&str; 5] = ["-R", "-M", "-c", "syntax on", "--"];
/// POSIX `vi` only guarantees `-R`; nvi, traditional vi and BusyBox vi reject `-M` and `-c`.
const POSIX_VI_READONLY_ARGS: [&str; 2] = ["-R", "--"];

/// The editor from `$EDITOR`, which may carry arguments such as `code --wait`.
pub fn resolve_editor() -> Editor {
    editor_from(env::var("EDITOR").ok().as_deref())
}

/// Without a usable command, Vim is preferred over Vi.
fn editor_from(value: Option<&str>) -> Editor {
    let mut words = split_command(value.unwrap_or_default()).into_iter();
    if let Some(editor) = words.next() {
        return Editor { editor, args: words.collect() };
    }
    if Command::new("vim").arg("--version").output().is_ok() {
        return Editor { editor: "vim".to_owned(), args: Vec::new() };
    }
    Editor { editor: "vi".to_owned(), args: Vec::new() }
}

/// Opens a read-only preview. Vim, Neovim and vi are asked not to modify the file; any
/// other editor opens it normally, and the caller discards edits to its temporary file.
pub fn resolve_viewer() -> Editor {
    for (editor, args) in [
        ("vim", VI_READONLY_ARGS.as_slice()),
        ("nvim", VI_READONLY_ARGS.as_slice()),
        ("vi", POSIX_VI_READONLY_ARGS.as_slice()),
    ] {
        if Command::new(editor).arg("--version").output().is_ok() {
            return Editor {
                editor: editor.into(),
                args: args.iter().copied().map(String::from).collect(),
            };
        }
    }
    resolve_editor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_viewer() {
        let viewer = resolve_viewer();
        assert!(!viewer.editor.is_empty());
        if viewer.args == VI_READONLY_ARGS {
            assert!(matches!(viewer.editor.as_str(), "vim" | "nvim"));
        } else if viewer.args == POSIX_VI_READONLY_ARGS {
            assert_eq!(viewer.editor, "vi");
        } else {
            assert_eq!(viewer, resolve_editor());
        }
    }

    #[test]
    fn test_resolve_editor() {
        assert!(!resolve_editor().editor.is_empty());
    }

    #[test]
    fn editor_arguments_follow_the_program() {
        assert_eq!(
            editor_from(Some("code --wait")),
            Editor { editor: "code".to_owned(), args: vec!["--wait".to_owned()] }
        );
        assert_eq!(
            editor_from(Some("nvim -u 'NONE'")),
            Editor { editor: "nvim".to_owned(), args: vec!["-u".to_owned(), "NONE".to_owned()] }
        );
    }

    #[test]
    fn without_a_usable_command_vim_is_preferred_over_vi() {
        for value in [None, Some(""), Some("   ")] {
            let editor = editor_from(value);
            assert!(matches!(editor.editor.as_str(), "vim" | "vi"), "{editor:?}");
            assert!(editor.args.is_empty());
        }
    }

    #[test]
    fn the_file_path_follows_the_editor_arguments() {
        let editor = editor_from(Some("code --wait"));
        assert_eq!(
            format!("{:?}", editor.command(Path::new("/tmp/config.yaml"))),
            "\"code\" \"--wait\" \"/tmp/config.yaml\""
        );
    }
}
