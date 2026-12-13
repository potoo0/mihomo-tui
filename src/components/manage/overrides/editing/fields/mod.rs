mod values;

use std::borrow::Cow;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::symbols::line;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use tui_input::Input;

use super::tabs::{TabContent, TabContext, TabKeyOutcome, ValidationOutcome};
use crate::app::action::Action;
use crate::store::manage::editable_fields::{EditableField, FieldEdit};
use crate::store::manage::overrides::{OverrideConfig, OverrideMetadata};
use crate::ui::input::input_request;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::arrow;
use crate::utils::validation::NonEmptyStr;

const FIELDS: &[EditableField<OverrideConfig>] = OverrideConfig::EDITABLE_FIELDS;
const NAME_ROW: usize = 0;
const NAME_REQUIRED: &str = "ui.name_required";

pub(super) struct FieldsTab {
    input: Input,
    selected: usize,
    input_error: Option<&'static str>,
}

impl FieldsTab {
    pub(super) fn new(name: &str, focus_name: bool) -> Self {
        let selected = usize::from(!focus_name && !FIELDS.is_empty());
        let input = if selected == NAME_ROW { name.into() } else { Input::default() };
        Self { input, selected, input_error: None }
    }

    fn selected_override_field(&self) -> Option<&'static EditableField<OverrideConfig>> {
        if self.selected == NAME_ROW {
            return None;
        }
        FIELDS.get(self.selected - 1)
    }

    fn is_input(&self) -> bool {
        self.selected == NAME_ROW
            || self
                .selected_override_field()
                .is_some_and(|field| matches!(field.edit, FieldEdit::Text { .. }))
    }

    fn focus(&mut self, row: usize, metadata: &OverrideMetadata) {
        if self.selected != row {
            self.selected = row;
            self.reload(metadata);
        }
    }

    fn update_input(&mut self, metadata: &mut OverrideMetadata) {
        let text = self.input.value();
        if self.selected == NAME_ROW {
            text.clone_into(&mut metadata.name);
            self.input_error = NonEmptyStr::try_from(text).err().map(|_| NAME_REQUIRED);
            return;
        }
        if let Some(FieldEdit::Text { error_key, set_text }) =
            self.selected_override_field().map(|field| &field.edit)
        {
            self.input_error = set_text(&mut metadata.overrides, text)
                .err()
                .map(|error| error_key.unwrap_or(error.message_key()));
        }
    }

    fn draw_name(&self, frame: &mut Frame, area: Rect, name: &str) {
        let focused = self.selected == NAME_ROW;
        let prefix = field_prefix(focused, rust_i18n::t!("ui.name"));
        if focused {
            let error = self.input_error.map(|key| rust_i18n::t!(key));
            draw_input(frame, area, prefix.cyan(), &self.input, error);
        } else {
            frame.render_widget(prefix + Span::raw(name), area);
        }
    }

    fn draw_field(
        &self,
        frame: &mut Frame,
        area: Rect,
        index: usize,
        field: &EditableField<OverrideConfig>,
        config: &OverrideConfig,
    ) {
        let focused = self.selected == index + 1;
        let prefix = field_prefix(focused, field.key.into());
        if focused && matches!(field.edit, FieldEdit::Text { .. }) {
            let error = self.input_error.map(|key| rust_i18n::t!(key));
            draw_input(frame, area, prefix.cyan(), &self.input, error);
        } else {
            let value = (field.display)(config).unwrap_or(Cow::Borrowed("<unset>"));
            let text = prefix + Span::raw(value);
            frame.render_widget(if focused { text.cyan() } else { text }, area);
        }
    }
}

impl TabContent for FieldsTab {
    fn shortcuts(&self) -> Vec<Shortcut> {
        let mut shortcuts = vec![Shortcut::new(vec![
            Fragment::key(arrow::UP),
            Fragment::label("shortcuts.nav").compact_sep("/"),
            Fragment::key(arrow::DOWN),
        ])];
        if !self.is_input() {
            shortcuts.push(Shortcut::key_label("Space", "shortcuts.toggle"));
        }
        shortcuts
    }

    fn reload(&mut self, metadata: &OverrideMetadata) {
        let value = if self.selected == NAME_ROW {
            Some(Cow::Borrowed(metadata.name.as_str()))
        } else {
            self.selected_override_field()
                .filter(|field| matches!(field.edit, FieldEdit::Text { .. }))
                .and_then(|field| (field.display)(&metadata.overrides))
        };
        self.input = value.unwrap_or_default().into_owned().into();
        self.input_error = None;
    }

    fn validate(&mut self, metadata: &OverrideMetadata) -> ValidationOutcome {
        if self.input_error.is_some() {
            return ValidationOutcome::Invalid;
        }
        if metadata.validated_name().is_err() {
            self.focus(NAME_ROW, metadata);
            self.input_error = Some(NAME_REQUIRED);
            return ValidationOutcome::Invalid;
        }
        ValidationOutcome::Valid
    }

    fn handle_key(
        &mut self,
        context: TabContext<'_>,
        event: KeyEvent,
    ) -> anyhow::Result<TabKeyOutcome> {
        let metadata = context.metadata;
        match (event.code, event.modifiers) {
            (KeyCode::Up | KeyCode::Down, KeyModifiers::NONE) => {
                if self.validate(metadata) == ValidationOutcome::Valid {
                    let was_input = self.is_input();
                    let delta = if event.code == KeyCode::Up { -1 } else { 1 };
                    let row = self.selected.saturating_add_signed(delta).min(FIELDS.len());
                    self.focus(row, metadata);
                    if self.is_input() != was_input {
                        return Ok(TabKeyOutcome::Action(Action::RefreshShortcuts));
                    }
                }
            }
            _ if self.is_input() => {
                let Some(request) = input_request(event) else { return Ok(TabKeyOutcome::Ignored) };
                if self.input.handle(request).is_some_and(|change| change.value) {
                    self.update_input(metadata);
                }
            }
            (KeyCode::Char(' '), KeyModifiers::NONE) => {
                let Some(FieldEdit::Toggle(toggle)) =
                    self.selected_override_field().map(|field| &field.edit)
                else {
                    return Ok(TabKeyOutcome::Ignored);
                };
                toggle(&mut metadata.overrides);
            }
            _ => return Ok(TabKeyOutcome::Ignored),
        }
        Ok(TabKeyOutcome::Consumed)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, metadata: &OverrideMetadata) {
        const ROWS: usize = FIELDS.len() + 2;
        let [name_area, divider_area, field_areas @ ..]: [Rect; ROWS] =
            Layout::vertical([Constraint::Length(1); ROWS]).areas(area);

        self.draw_name(frame, name_area, &metadata.name);
        let divider = line::HORIZONTAL.repeat(usize::from(divider_area.width)).dark_gray();
        frame.render_widget(Line::from(divider), divider_area);

        for (index, (area, field)) in field_areas.into_iter().zip(FIELDS).enumerate() {
            self.draw_field(frame, area, index, field, &metadata.overrides);
        }
    }
}

fn field_prefix(focused: bool, label: Cow<'_, str>) -> Line<'_> {
    let marker = if focused { "› " } else { "  " };
    Line::from_iter([marker.into(), label, ": ".into()])
}

fn draw_input(
    frame: &mut Frame,
    area: Rect,
    prefix: Line<'_>,
    input: &Input,
    error: Option<Cow<'_, str>>,
) {
    let prefix_width = u16::try_from(prefix.width()).unwrap_or(u16::MAX);
    let error_line = error.map(|error| Line::from_iter(["  ".into(), error]).light_red());
    let error_width = error_line.as_ref().map_or(0, |line| {
        u16::try_from(line.width())
            .unwrap_or(u16::MAX)
            .min(area.width.saturating_sub(prefix_width).saturating_sub(1))
    });
    let [prefix_area, input_area, error_area] = Layout::horizontal([
        Constraint::Length(prefix_width),
        Constraint::Min(0),
        Constraint::Length(error_width),
    ])
    .areas(area);
    frame.render_widget(prefix, prefix_area);

    let last_column = input_area.width.saturating_sub(1);
    let scroll = input.visual_scroll(usize::from(last_column));
    let offset = u16::try_from(scroll).unwrap_or(u16::MAX);
    let text = Line::from(input.value());
    let text = if let Some(error) = error_line {
        frame.render_widget(error, error_area);
        text.light_red().underlined()
    } else {
        text
    };
    frame.render_widget(Paragraph::new(text).scroll((0, offset)), input_area);
    if !input_area.is_empty() {
        let cursor = input.visual_cursor().saturating_sub(scroll);
        let column = u16::try_from(cursor).unwrap_or(u16::MAX).min(last_column);
        frame.set_cursor_position((input_area.x + column, input_area.y));
    }
}
