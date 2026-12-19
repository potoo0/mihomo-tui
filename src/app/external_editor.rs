use std::path::Path;

use anyhow::Result;
use tracing::{error, info};

use super::App;
use crate::app::action::Action;
use crate::ui::terminal::Tui;
use crate::utils::editor::Editor;

impl App {
    pub(super) fn handle_spawn_external_editor(
        &self,
        tui: &mut Tui,
        editor: &Editor,
        filepath: &Path,
    ) -> Result<()> {
        tui.release_terminal()?;

        let name = editor.editor.as_str();
        info!("Spawning external editor `{}` for file `{:?}`...", name, filepath);
        // print to stdout, so that user can see it in terminal
        println!("Spawning external editor `{}` for file `{:?}`...", name, filepath);
        match editor.command(filepath).status() {
            Ok(status) => {
                if !status.success() {
                    error!(
                        editor = name,
                        status_code = ?status.code(),
                        "Editor exited with non-zero status"
                    );
                    let msg = rust_i18n::t!("editor.exit_status", editor = name, status = status)
                        .to_string();
                    self.action_tx
                        .send(Action::Error(("actions.spawn_external_editor", msg).into()))?;
                }
            }
            Err(e) => {
                error!("Failed to spawn editor `{}`: {}", name, e);
                self.action_tx.send(Action::Error(("actions.spawn_external_editor", e).into()))?;
            }
        }

        tui.enter()?;
        tui.clear_screen()?;

        Ok(())
    }
}
