use std::borrow::Cow;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};
use strum::{IntoEnumIterator, VariantArray};
use tui_input::Input;

use super::reading::ReadingStage;
use super::saving::SavingStage;
use super::{FormContext, Stage, Transition, error_style};
use crate::store::manage::profile::{ProfileMetadata, ProfileSource, ProfileSourceKind};
use crate::ui::input::input_request;
use crate::ui::shortcut::Shortcut;
use crate::ui::symbols::key;
use crate::utils::validation::NonEmptyStr;

#[derive(Clone, Copy, Default, PartialEq, Eq, VariantArray)]
enum Field {
    #[default]
    Name,
    Type,
    Source,
}

impl Field {
    fn label(self, source_kind: ProfileSourceKind) -> Cow<'static, str> {
        match self {
            Self::Name => rust_i18n::t!("ui.name"),
            Self::Type => rust_i18n::t!("profile.field.source_type"),
            Self::Source => rust_i18n::t!(<&str>::from(source_kind)),
        }
    }

    fn step(self, delta: isize) -> Self {
        let count = Self::VARIANTS.len() as isize;
        let index = (self as isize + delta.rem_euclid(count)) % count;
        Self::VARIANTS[index as usize]
    }
}

#[derive(Default)]
pub(super) struct FormDraft {
    name: Input,
    source: Input,
    source_kind: ProfileSourceKind,
    field: Field,
}

impl From<&ProfileMetadata> for FormDraft {
    fn from(metadata: &ProfileMetadata) -> Self {
        let source = match &metadata.source {
            ProfileSource::Url { url } => url.clone(),
            ProfileSource::File { path } => path.to_string_lossy().into_owned(),
        };
        Self {
            name: metadata.name.clone().into(),
            source: source.into(),
            source_kind: ProfileSourceKind::from(&metadata.source),
            field: Field::default(),
        }
    }
}

impl FormDraft {
    fn metadata(&self, config_dir: &Path) -> Result<ProfileMetadata> {
        let name = NonEmptyStr::try_from(self.name.value())
            .map_err(|_| anyhow::anyhow!("{}", rust_i18n::t!("ui.name_required")))?;
        let source = self.source.value().trim();
        ensure!(!source.is_empty(), "{}", rust_i18n::t!("profile.source_required"));
        let source = match self.source_kind {
            ProfileSourceKind::Url => ProfileSource::Url { url: source.to_owned() },
            ProfileSourceKind::File => ProfileSource::File { path: config_dir.join(source) },
        };
        Ok(ProfileMetadata { name: name.as_str().to_owned(), source, overrides: Vec::new() })
    }

    pub(super) fn draw_fields(
        &self,
        frame: &mut Frame,
        area: Rect,
        show_cursor: bool,
        reveal_url: bool,
    ) -> Rect {
        let [name, source_type, source, help] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(0),
        ])
        .areas(area);
        self.draw_input(frame, name, &self.name, Field::Name, show_cursor, false);
        self.draw_source_type(frame, source_type);
        let mask_source = self.source_kind == ProfileSourceKind::Url && !reveal_url;
        self.draw_input(frame, source, &self.source, Field::Source, show_cursor, mask_source);
        help
    }

    fn draw_source_type(&self, frame: &mut Frame, area: Rect) {
        let options: Line<'_> = ProfileSourceKind::iter()
            .enumerate()
            .flat_map(|(index, kind)| {
                let spacing = if index == 0 { "" } else { "    " };
                let marker =
                    if kind == self.source_kind { "(*) ".light_cyan() } else { Span::raw("( ) ") };
                [Span::raw(spacing), marker, Span::raw(rust_i18n::t!(<&str>::from(kind)))]
            })
            .collect();
        let block = field_block(Field::Type.label(self.source_kind), self.field == Field::Type);
        frame.render_widget(Paragraph::new(options).block(block), area);
    }

    fn draw_input(
        &self,
        frame: &mut Frame,
        area: Rect,
        input: &Input,
        field: Field,
        show_cursor: bool,
        masked: bool,
    ) {
        let focused = self.field == field;
        let block = field_block(field.label(self.source_kind), focused);
        let inner = block.inner(area);
        let last_column = inner.width.saturating_sub(1);
        let (text, cursor, scroll) = if masked {
            let columns = usize::from(inner.width);
            let cursor = input.cursor();
            let scroll = cursor.saturating_sub(usize::from(last_column));
            let visible = input.value().chars().count().saturating_sub(scroll).min(columns);
            ("•".repeat(visible), cursor, scroll)
        } else {
            (
                input.value().to_owned(),
                input.visual_cursor(),
                input.visual_scroll(usize::from(last_column)),
            )
        };
        let offset = if masked { 0 } else { u16::try_from(scroll).unwrap_or(u16::MAX) };
        frame.render_widget(Paragraph::new(text).scroll((0, offset)).block(block), area);
        if show_cursor && focused && !inner.is_empty() {
            let cursor = u16::try_from(cursor.saturating_sub(scroll)).unwrap_or(u16::MAX);
            frame.set_cursor_position((inner.x + cursor.min(last_column), inner.y));
        }
    }
}

fn field_block(label: Cow<'_, str>, focused: bool) -> Block<'_> {
    let style = if focused { Style::default().cyan() } else { Style::default() };
    Block::bordered().title(label).border_style(style)
}

#[derive(Default)]
pub(super) struct EditingStage {
    error: Option<String>,
    reveal_url_until: Option<Instant>,
}

impl EditingStage {
    fn submit(&mut self, draft: &FormDraft, context: &FormContext<'_>) -> Option<Transition> {
        let mut metadata = match draft.metadata(context.config_dir) {
            Ok(metadata) => metadata,
            Err(error) => {
                self.error = Some(error.to_string());
                return None;
            }
        };

        if let Some(target) = context.target {
            // Keep the existing snapshot when only the name changes.
            if metadata.source == target.metadata.source {
                // Skip saving when neither the source nor the name changed.
                if metadata.name == target.metadata.name {
                    return Some(Transition::Close);
                }
                return Some(Transition::To(Stage::Saving(SavingStage::rename(
                    context.storage,
                    target.id.clone(),
                    metadata.name,
                ))));
            }
            metadata.overrides.clone_from(&target.metadata.overrides);
        }

        Some(Transition::To(Stage::Reading(ReadingStage::start(metadata))))
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect, draft: &FormDraft) {
        let reveal_url = self.reveal_url_until.is_some_and(|deadline| Instant::now() < deadline);
        let help = draft.draw_fields(frame, area, true, reveal_url);
        let message = self
            .error
            .as_deref()
            .map_or_else(|| rust_i18n::t!("profile.source_hint").into_owned(), str::to_owned);
        frame.render_widget(
            Paragraph::new(message)
                .style(error_style(self.error.is_some()))
                .wrap(Wrap { trim: true }),
            help,
        );
    }

    pub(super) fn shortcuts(&self) -> Vec<Shortcut> {
        vec![
            Shortcut::key_label(key::TAB, "shortcuts.focus"),
            Shortcut::key_label("Space", "shortcuts.type"),
            Shortcut::key_label(key::ENTER, "shortcuts.next"),
            Shortcut::key_label("Esc", "shortcuts.cancel"),
        ]
    }

    pub(super) fn handle_key(
        &mut self,
        event: KeyEvent,
        draft: &mut FormDraft,
        context: &FormContext<'_>,
    ) -> Option<Transition> {
        match (event.code, event.modifiers) {
            (KeyCode::Esc, _) => return Some(Transition::Close),
            (KeyCode::Tab, KeyModifiers::NONE) => draft.field = draft.field.step(1),
            (KeyCode::BackTab, KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                draft.field = draft.field.step(-1);
            }
            (KeyCode::Enter, KeyModifiers::NONE) if draft.field == Field::Source => {
                return self.submit(draft, context);
            }
            (KeyCode::Enter, KeyModifiers::NONE) => draft.field = draft.field.step(1),
            (KeyCode::Char(' '), KeyModifiers::NONE) if draft.field == Field::Type => {
                draft.source_kind = match draft.source_kind {
                    ProfileSourceKind::Url => {
                        draft.source = Input::default();
                        ProfileSourceKind::File
                    }
                    ProfileSourceKind::File => ProfileSourceKind::Url,
                };
            }
            _ if let Some(request) = input_request(event) => match draft.field {
                Field::Name => _ = draft.name.handle(request),
                Field::Source => {
                    let change = draft.source.handle(request);
                    if draft.source_kind == ProfileSourceKind::Url
                        && change.is_some_and(|change| change.value)
                    {
                        self.reveal_url_until = Some(Instant::now() + Duration::from_secs(3));
                    }
                }
                Field::Type => (),
            },
            _ => (),
        }
        if draft.field != Field::Source {
            self.reveal_url_until = None;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::store::manage::profile::ProfileStorage;

    #[test]
    fn url_is_visible_only_after_editing_while_focused_and_before_deadline() -> Result<()> {
        let mut draft = FormDraft {
            source: "https://example.invalid".into(),
            field: Field::Source,
            ..FormDraft::default()
        };
        let mut stage = EditingStage::default();
        let storage = ProfileStorage::new(".".into());
        let context = FormContext { config_dir: Path::new("."), storage: &storage, target: None };
        let mut terminal = Terminal::new(TestBackend::new(64, 12))?;
        let mut shows_url = |stage: &EditingStage, draft: &FormDraft| -> Result<bool> {
            terminal.draw(|frame| stage.draw(frame, frame.area(), draft))?;
            let rendered: String =
                terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect();
            Ok(rendered.contains("https://"))
        };

        assert!(!shows_url(&stage, &draft)?);
        stage.handle_key(KeyCode::Left.into(), &mut draft, &context);
        assert!(!shows_url(&stage, &draft)?);
        stage.handle_key(KeyCode::Backspace.into(), &mut draft, &context);
        assert!(shows_url(&stage, &draft)?);

        stage.reveal_url_until = Some(Instant::now());
        assert!(!shows_url(&stage, &draft)?);
        stage.handle_key(KeyCode::Char('x').into(), &mut draft, &context);
        assert!(shows_url(&stage, &draft)?);
        stage.handle_key(KeyCode::Tab.into(), &mut draft, &context);
        assert!(!shows_url(&stage, &draft)?);
        for _ in 0..2 {
            stage.handle_key(KeyCode::Tab.into(), &mut draft, &context);
        }
        assert!(!shows_url(&stage, &draft)?);
        Ok(())
    }

    #[test]
    fn long_profile_name_reserves_a_cursor_cell_after_the_last_character() {
        let draft = FormDraft { name: "profiles".into(), ..FormDraft::default() };
        let mut terminal = Terminal::new(TestBackend::new(8, 3)).unwrap();
        terminal
            .draw(|frame| {
                draft.draw_input(frame, frame.area(), &draft.name, Field::Name, true, false);
            })
            .unwrap();

        let cursor = terminal.get_cursor_position().unwrap();
        assert_eq!((cursor.x, cursor.y), (6, 1));
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(5, 1)].symbol(), "s");
        assert_eq!(buffer[(6, 1)].symbol(), " ");
    }
}
