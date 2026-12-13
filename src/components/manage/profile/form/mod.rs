mod editing;
mod preview;
mod reading;
mod saving;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use crossterm::event::KeyEvent;
use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, BorderType};
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::UnboundedSender;

use self::editing::{EditingStage, FormDraft};
use self::preview::PreviewStage;
use self::reading::ReadingStage;
use self::saving::SavingStage;
use super::poll;
use crate::app::action::{Action, ManageAction};
use crate::app::message::AppMessage;
use crate::components::manage::ManagePopupId;
use crate::components::{Component, ComponentContext, PopupComponent, PopupId};
use crate::store::manage::profile::{ProfileEntry, ProfileStorage};
use crate::ui::layout::{popup_area, top_title_line_text};
use crate::ui::shortcut::Shortcut;
use crate::ui::status::{Status, StatusWidget};

enum Stage {
    Editing(EditingStage),
    Reading(ReadingStage),
    Preview(PreviewStage),
    Saving(SavingStage),
}

enum Transition {
    To(Stage),
    Failed { stage: Stage, error: AppMessage },
    Close,
    Saved(String),
    Emit(Action),
}

pub(super) struct FormContext<'a> {
    pub(super) config_dir: &'a Path,
    pub(super) storage: &'a ProfileStorage,
    pub(super) target: Option<&'a ProfileEntry>,
}

impl Stage {
    fn status(&self) -> Option<Status> {
        match self {
            Self::Reading(_) => Some(Status::Loading),
            Self::Saving(_) => Some(Status::Saving),
            Self::Editing(_) | Self::Preview(_) => None,
        }
    }

    fn popup_size(&self) -> (Constraint, Constraint) {
        match self {
            Self::Preview(_) => (Constraint::Max(88), Constraint::Percentage(90)),
            Self::Saving(stage) if stage.preview.is_some() => {
                (Constraint::Max(88), Constraint::Percentage(90))
            }
            _ => (Constraint::Max(64), Constraint::Max(15)),
        }
    }

    fn shortcuts(&self) -> Vec<Shortcut> {
        match self {
            Self::Editing(stage) => stage.shortcuts(),
            Self::Reading(stage) => stage.shortcuts(),
            Self::Preview(stage) => stage.shortcuts(),
            Self::Saving(_) => Vec::new(),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, draft: &FormDraft) {
        match self {
            Self::Editing(stage) => stage.draw(frame, area, draft),
            Self::Reading(_) => _ = draft.draw_fields(frame, area, false, false),
            Self::Preview(stage) => stage.draw(frame, area),
            Self::Saving(stage) => match &mut stage.preview {
                Some(preview) => preview.draw(frame, area),
                None => _ = draft.draw_fields(frame, area, false, false),
            },
        }
    }

    fn handle_key(
        &mut self,
        event: KeyEvent,
        draft: &mut FormDraft,
        context: &FormContext<'_>,
    ) -> Option<Transition> {
        match self {
            Self::Editing(stage) => stage.handle_key(event, draft, context),
            Self::Reading(stage) => stage.handle_key(event),
            Self::Preview(stage) => stage.handle_key(event, context),
            Self::Saving(_) => None,
        }
    }

    fn update(&mut self, action: Action) -> Option<Transition> {
        match (self, action) {
            (Self::Reading(stage), Action::Tick) => stage.update(),
            (Self::Saving(stage), Action::Tick) => stage.update(),
            (Self::Preview(stage), Action::SpawnExternalEditor { filepath, .. }) => {
                // The app forwards this action after the editor exits.
                stage.finish_external_view(&filepath);
                None
            }
            _ => None,
        }
    }
}

pub struct ProfileFormComponent {
    /// Base directory for relative local source paths.
    config_dir: PathBuf,
    actions: UnboundedSender<Action>,
    storage: ProfileStorage,
    target: Option<Arc<ProfileEntry>>,

    draft: FormDraft,
    stage: Stage,
    throbber: ThrobberState,
}

impl ProfileFormComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        let config_dir = ctx
            .config_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        Self {
            config_dir: config_dir.to_path_buf(),
            actions: ctx.actions.clone(),
            storage: ProfileStorage::for_current_user(),
            target: None,

            draft: FormDraft::default(),
            stage: Stage::Editing(EditingStage::default()),
            throbber: ThrobberState::default(),
        }
    }

    fn apply_transition(&mut self, transition: Option<Transition>) -> Result<Option<Action>> {
        match transition {
            Some(Transition::To(stage)) => {
                self.stage = stage;
                self.throbber = ThrobberState::default();
                Ok(Some(Action::RefreshShortcuts))
            }
            Some(Transition::Failed { stage, error }) => {
                self.stage = stage;
                self.actions.send(Action::RefreshShortcuts)?;
                Ok(Some(Action::Error(error)))
            }
            Some(Transition::Close) => Ok(Some(self.close_action())),
            Some(Transition::Saved(id)) => {
                self.actions.send(ManageAction::ProfileSaved(id).into())?;
                Ok(Some(self.close_action()))
            }
            Some(Transition::Emit(action)) => Ok(Some(action)),
            None => Ok(None),
        }
    }
}

impl PopupComponent for ProfileFormComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::Manage(ManagePopupId::ProfileForm)
    }
}

impl Component for ProfileFormComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        self.stage.shortcuts()
    }

    fn handle_key_event(&mut self, event: KeyEvent) -> Result<Option<Action>> {
        let context = FormContext {
            config_dir: &self.config_dir,
            storage: &self.storage,
            target: self.target.as_deref(),
        };
        let transition = self.stage.handle_key(event, &mut self.draft, &context);
        self.apply_transition(transition)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if let Action::Manage(ManageAction::ProfileFormRequest(target)) = action {
            self.draft = target
                .as_ref()
                .map_or_else(FormDraft::default, |entry| FormDraft::from(&entry.metadata));
            self.target = target;
            return self
                .apply_transition(Some(Transition::To(Stage::Editing(EditingStage::default()))));
        }
        if matches!(action, Action::Tick) && self.stage.status().is_some() {
            self.throbber.calc_next();
        }
        let transition = self.stage.update(action);
        self.apply_transition(transition)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let (width, height) = self.stage.popup_size();
        let area = popup_area(frame, area, width, height);
        let title_key =
            if self.target.is_some() { "titles.profile_edit" } else { "titles.profile_add" };
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Color::LightBlue)
            .title(top_title_line_text(rust_i18n::t!(title_key), Style::default()));
        if let Some(status) = self.stage.status() {
            block = block.title_top(StatusWidget::new(status).line(&self.throbber).right_aligned());
        }
        let content = block.inner(area);
        frame.render_widget(block, area);
        self.stage.draw(frame, content, &self.draft);
        Ok(())
    }
}

fn error_style(error: bool) -> Style {
    if error { Style::default().light_red() } else { Style::default() }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crossterm::event::KeyCode;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use tokio::sync::mpsc;
    use tokio::time::{sleep, timeout};

    use super::*;
    use crate::components::FocusTarget;
    use crate::store::manage::profile::ProfileSource;

    async fn next_tick_action(form: &mut ProfileFormComponent) -> Action {
        timeout(Duration::from_secs(5), async {
            loop {
                if let Some(action) = form.update(Action::Tick).unwrap() {
                    return action;
                }
                sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("profile task should finish")
    }

    #[tokio::test]
    async fn add_resolves_relative_paths_and_saves_only_after_preview() {
        let directory = tempfile::tempdir().unwrap();
        let (actions, mut events) = mpsc::unbounded_channel();
        let ctx = ComponentContext {
            config_path: directory.path().join("config.yaml"),
            actions,
            ..ComponentContext::test_ctx()
        };
        let input_path = directory.path().join("input.yaml");
        std::fs::write(&input_path, "mode: rule\nsecret: example-secret\n").unwrap();
        let mut form = ProfileFormComponent {
            storage: ProfileStorage::new(directory.path().to_path_buf()),
            ..ProfileFormComponent::new(&ctx)
        };

        for key in "Local"
            .chars()
            .map(KeyCode::Char)
            .chain([KeyCode::Tab, KeyCode::Tab])
            .chain("https://example.invalid/subscription".chars().map(KeyCode::Char))
            .chain([KeyCode::BackTab, KeyCode::Char(' '), KeyCode::Tab])
            .chain("input.yaml".chars().map(KeyCode::Char))
        {
            form.handle_key_event(KeyEvent::from(key)).unwrap();
        }

        form.handle_key_event(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(form.stage, Stage::Reading(_)));
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| form.draw(frame, frame.area()).unwrap()).unwrap();
        let rendered: String =
            terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("Local"));
        assert!(rendered.contains("input.yaml"));
        assert!(!rendered.contains(rust_i18n::t!("profile.source_hint").as_ref()));

        let back = form.handle_key_event(KeyEvent::from(KeyCode::Esc)).unwrap();
        assert!(matches!(back, Some(Action::RefreshShortcuts)));
        assert!(matches!(form.stage, Stage::Editing(_)));

        std::fs::write(&input_path, "[]").unwrap();
        form.handle_key_event(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(
            next_tick_action(&mut form).await,
            Action::Error(error) if error.title == "actions.read_profile_source"
        ));
        assert!(matches!(form.stage, Stage::Editing(_)));
        assert!(matches!(events.try_recv(), Ok(Action::RefreshShortcuts)));
        std::fs::write(&input_path, "mode: rule\nsecret: example-secret\n").unwrap();

        form.handle_key_event(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(form.stage, Stage::Reading(_)));
        assert!(matches!(next_tick_action(&mut form).await, Action::RefreshShortcuts));
        assert!(matches!(form.stage, Stage::Preview(_)));
        assert!(form.storage.scan().unwrap().entries.is_empty());

        let view = form.handle_key_event(KeyEvent::from(KeyCode::Char('v'))).unwrap().unwrap();
        let Action::SpawnExternalEditor { editor, filepath } = &view else {
            panic!("view should open the redacted preview");
        };
        assert_eq!(editor, &crate::utils::editor::resolve_viewer());
        let filepath = filepath.clone();
        let preview = std::fs::read_to_string(&filepath).unwrap();
        assert!(preview.contains("mode: rule"));
        assert!(!preview.contains("example-secret"));
        form.update(view).unwrap();
        assert!(!filepath.exists());
        assert!(matches!(form.stage, Stage::Preview(_)));

        form.handle_key_event(KeyEvent::from(KeyCode::Esc)).unwrap();
        assert!(matches!(form.stage, Stage::Editing(_)));
        form.handle_key_event(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(next_tick_action(&mut form).await, Action::RefreshShortcuts));
        assert!(matches!(form.stage, Stage::Preview(_)));

        let profiles_path = directory.path().join("profiles");
        std::fs::write(&profiles_path, "").unwrap();
        form.handle_key_event(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(
            next_tick_action(&mut form).await,
            Action::Error(error) if error.title == "actions.save_profile"
        ));
        assert!(matches!(form.stage, Stage::Preview(_)));
        assert!(matches!(events.try_recv(), Ok(Action::RefreshShortcuts)));
        std::fs::remove_file(&profiles_path).unwrap();

        form.handle_key_event(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(form.stage, Stage::Saving(_)));
        assert!(matches!(
            next_tick_action(&mut form).await,
            Action::Unfocus(FocusTarget::Popup(PopupId::Manage(ManagePopupId::ProfileForm)))
        ));
        let Action::Manage(ManageAction::ProfileSaved(id)) = events.try_recv().unwrap() else {
            panic!("the form should report the saved profile");
        };
        let profiles = form.storage.scan().unwrap();
        assert_eq!(profiles.entries[0].id, id);
        assert!(matches!(&profiles.entries[0].metadata.source,
            ProfileSource::File { path } if path == &input_path));
    }

    #[tokio::test]
    async fn edit_preserves_the_profile_and_only_replaces_a_previewed_source() {
        use crate::store::manage::profile::{PROFILE_SOURCE_FILE, ProfileMetadata, SourceSnapshot};

        let directory = tempfile::tempdir().unwrap();
        let (actions, mut events) = mpsc::unbounded_channel();
        let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
        let storage = ProfileStorage::new(directory.path().to_path_buf());
        let original = b"mode: rule\n";
        let metadata = ProfileMetadata {
            name: "Original".into(),
            source: ProfileSource::File { path: directory.path().join("missing.yaml") },
            overrides: vec!["shared".into()],
        };
        let snapshot = SourceSnapshot::try_from(original.to_vec()).unwrap();
        let id = storage.create(&metadata, &snapshot).unwrap();
        let snapshot_path = directory.path().join("profiles").join(&id).join(PROFILE_SOURCE_FILE);
        let mut form =
            ProfileFormComponent { storage: storage.clone(), ..ProfileFormComponent::new(&ctx) };
        let entry = || storage.scan().unwrap().entries.remove(0);

        form.update(ManageAction::ProfileFormRequest(Some(Arc::new(entry()))).into()).unwrap();
        for key in [KeyCode::Char('!'), KeyCode::Tab, KeyCode::Tab, KeyCode::Enter] {
            form.handle_key_event(KeyEvent::from(key)).unwrap();
        }
        assert!(matches!(form.stage, Stage::Saving(_)));
        assert!(matches!(next_tick_action(&mut form).await, Action::Unfocus(_)));
        assert!(
            matches!(events.try_recv(), Ok(Action::Manage(ManageAction::ProfileSaved(saved))) if saved == id)
        );
        let renamed = entry();
        assert!(renamed.metadata.name.contains('!'));
        assert_eq!(renamed.metadata.source, metadata.source);
        assert_eq!(renamed.metadata.overrides, metadata.overrides);
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), original);

        let replacement = directory.path().join("replacement.yaml");
        std::fs::write(&replacement, "mode: global\n").unwrap();
        let mut draft_metadata = renamed.metadata.clone();
        draft_metadata.source = ProfileSource::File { path: replacement.clone() };
        form.update(ManageAction::ProfileFormRequest(Some(Arc::new(renamed))).into()).unwrap();
        form.draft = FormDraft::from(&draft_metadata);
        for key in [KeyCode::Tab, KeyCode::Tab, KeyCode::Enter] {
            form.handle_key_event(KeyEvent::from(key)).unwrap();
        }
        assert!(matches!(next_tick_action(&mut form).await, Action::RefreshShortcuts));
        assert!(matches!(form.stage, Stage::Preview(_)));
        assert_eq!(entry().metadata.source, metadata.source);
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), original);

        std::fs::write(&replacement, "mode: direct\n").unwrap();
        form.handle_key_event(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(matches!(next_tick_action(&mut form).await, Action::Unfocus(_)));
        assert!(
            matches!(events.try_recv(), Ok(Action::Manage(ManageAction::ProfileSaved(saved))) if saved == id)
        );
        let changed = entry();
        assert_eq!(changed.id, id);
        assert_eq!(changed.metadata.source, draft_metadata.source);
        assert_eq!(changed.metadata.overrides, metadata.overrides);
        assert_eq!(std::fs::read_to_string(snapshot_path).unwrap(), "mode: global\n");
    }
}
