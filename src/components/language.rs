use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, List, ListItem, ListState};
use strum::{EnumCount, IntoEnumIterator};
use tokio::sync::mpsc::UnboundedSender;

use crate::app::action::Action;
use crate::components::{Component, ComponentContext, PopupComponent, PopupId};
use crate::i18n::{self, Language};
use crate::ui::layout::{bottom_title_line_text, popup_area, top_title_line};
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::{arrow, dot, key};

pub struct LanguageComponent {
    action_tx: UnboundedSender<Action>,

    navigator: ScrollableNavigator,
    state: ListState,
    persist_preference: bool,
}

impl LanguageComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        Self {
            action_tx: ctx.actions.clone(),

            navigator: ScrollableNavigator { focused: Some(0), ..Default::default() },
            state: Default::default(),
            persist_preference: ctx.config.runtime_config,
        }
    }
}

impl PopupComponent for LanguageComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::Language
    }
}

impl Component for LanguageComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        vec![
            Shortcut::new(vec![
                Fragment::key(arrow::UP),
                Fragment::sep("/"),
                Fragment::key("PgUp"),
                Fragment::sep("/"),
                Fragment::key("g"),
                Fragment::label("shortcuts.nav").compact_sep("/"),
                Fragment::key("G"),
                Fragment::sep("/"),
                Fragment::key("PgDn"),
                Fragment::sep("/"),
                Fragment::key(arrow::DOWN),
            ]),
            Shortcut::key_label(key::ENTER, "shortcuts.apply"),
            Shortcut::key_label("Esc", "shortcuts.cancel"),
        ]
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                return Ok(Some(self.close_action()));
            }
            KeyCode::Enter => {
                let Some(selected) = self.navigator.focused else { return Ok(None) };
                let language = Language::iter().nth(selected).unwrap();
                // Re-confirming the active language is a no-op: close the popup
                // without a redundant config save.
                if language != i18n::language() {
                    self.action_tx.send(Action::LanguageChanged(language))?;
                }
                return Ok(Some(self.close_action()));
            }
            _ => _ = self.navigator.handle_key_event(false, key),
        }
        Ok(None)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if matches!(action, Action::LanguageSelect) {
            self.navigator.focused =
                Some(Language::iter().position(|value| value == i18n::language()).unwrap_or(0));
            self.navigator.scroller.position(0);
            self.state = ListState::default();
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let area = popup_area(frame, area, Constraint::Length(50), Constraint::Length(18));
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(top_title_line("tabs.language", Style::default()))
            .title_bottom(bottom_title_line_text(
                rust_i18n::t!(preference_note_key(self.persist_preference)),
                Style::default(),
            ));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        self.navigator.length(Language::COUNT, usize::from(inner.height));
        if let Some(focused) = self.navigator.focused {
            self.navigator.focus(focused);
        }
        let position = self.navigator.scroller.pos();
        let rows = Language::iter()
            .enumerate()
            .skip(position)
            .take(self.navigator.scroller.end_pos() - position)
            .map(|(_index, language)| {
                let marker = if language == i18n::language() { dot::BLACK } else { dot::WHITE };
                ListItem::new(Line::from(vec![
                    Span::styled(marker, Color::LightCyan),
                    Span::raw(" "),
                    Span::raw(language.native_name()),
                ]))
            });
        let list = List::new(rows.collect::<Vec<_>>())
            .highlight_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::REVERSED));
        *self.state.selected_mut() =
            self.navigator.focused.map(|index| index.saturating_sub(position));
        frame.render_stateful_widget(list, inner, &mut self.state);
        self.navigator.render(frame, area.inner(Margin::new(0, 1)));
        Ok(())
    }
}

/// Whether the preference persists depends on the `runtime-config` setting.
fn preference_note_key(persist: bool) -> &'static str {
    if persist { "language.preference_saved" } else { "language.preference_session_only" }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crossterm::event::KeyModifiers;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::components::FocusTarget;
    use crate::ui::layout::{BOTTOM_TITLE_LEFT, BOTTOM_TITLE_RIGHT};

    #[test]
    fn cancel_does_not_apply_candidate() {
        let mut component = LanguageComponent::new(&ComponentContext::test_ctx());
        component.handle_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)).unwrap();
        for key in [KeyCode::Esc, KeyCode::Char('q')] {
            assert!(matches!(
                component.handle_key_event(KeyEvent::new(key, KeyModifiers::NONE)).unwrap(),
                Some(Action::Unfocus(FocusTarget::Popup(PopupId::Language)))
            ));
        }
    }

    #[test]
    fn preference_note_follows_runtime_config_setting() {
        let mut config = crate::config::default_config().unwrap();
        let component = LanguageComponent::new(&ComponentContext {
            config: Arc::new(config.clone()),
            ..ComponentContext::test_ctx()
        });
        assert_eq!(preference_note_key(component.persist_preference), "language.preference_saved");

        config.runtime_config = false;
        let component = LanguageComponent::new(&ComponentContext {
            config: Arc::new(config),
            ..ComponentContext::test_ctx()
        });
        assert_eq!(
            preference_note_key(component.persist_preference),
            "language.preference_session_only"
        );

        for persist in [true, false] {
            let key = preference_note_key(persist);
            assert_ne!(rust_i18n::t!(key, locale = "en").as_ref(), key, "{key}: missing entry");
        }
    }

    #[test]
    fn preference_note_is_rendered_in_full() -> Result<()> {
        for persist in [true, false] {
            let mut config = crate::config::default_config()?;
            config.runtime_config = persist;
            let mut component = LanguageComponent::new(&ComponentContext {
                config: Arc::new(config),
                ..ComponentContext::test_ctx()
            });
            let mut terminal = Terminal::new(TestBackend::new(60, 24))?;
            terminal.draw(|frame| component.draw(frame, frame.area()).unwrap())?;

            let buffer = terminal.backend().buffer();
            let bottom_row = (0..24u16)
                .map(|y| (0..60u16).map(|x| buffer[(x, y)].symbol()).collect::<String>())
                .find(|row| row.trim_start().starts_with('╰'))
                .map(|row| row.trim().to_owned())
                .expect("language popup renders a bottom border");

            let note = rust_i18n::t!(preference_note_key(persist));
            let decorated = format!("{BOTTOM_TITLE_LEFT}{note}{BOTTOM_TITLE_RIGHT}");
            assert!(
                bottom_row.starts_with(&format!("╰{decorated}")),
                "persist={persist}: preference note was truncated\n{bottom_row}"
            );
            assert!(
                bottom_row.ends_with('╯'),
                "persist={persist}: bottom border corner was overwritten\n{bottom_row}"
            );
        }
        Ok(())
    }

    #[test]
    fn preference_notes_fit_the_bottom_border() {
        // Popup width 50 - 2×2 margin - 2 border columns - 4 decoration cells.
        const NOTE_BUDGET: usize = 40;

        for persist in [true, false] {
            for locale in ["en", "zh-CN"] {
                let note = rust_i18n::t!(preference_note_key(persist), locale = locale);
                let width = Span::raw(note.as_ref()).width();
                assert!(
                    width <= NOTE_BUDGET,
                    "locale={locale} persist={persist}: {width} columns exceed {NOTE_BUDGET}"
                );
            }
        }
    }
}
