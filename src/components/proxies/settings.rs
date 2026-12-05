use std::borrow::Cow;
use std::cmp::PartialEq;
use std::num::NonZeroUsize;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::prelude::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use strum::{Display, EnumIter, IntoEnumIterator};
use tokio::sync::mpsc::UnboundedSender;
use tui_input::Input;

use crate::app::action::Action;
use crate::components::{Component, ComponentContext, PopupComponent, PopupId};
use crate::config::LatencyThreshold;
use crate::store::hub::StoreRef;
use crate::store::proxy::ProxySetting;
use crate::ui::input::input_request;
use crate::ui::layout::{
    BOTTOM_TITLE_LEFT, BOTTOM_TITLE_RIGHT, bottom_title_line_text, ellipsize, popup_area,
    top_title_line,
};
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::key;

const LINE_HEIGHT: u16 = 3;

#[derive(Debug, Default, Copy, Clone, PartialEq, Display, EnumIter)]
pub enum ProxySettingField {
    #[default]
    #[strum(to_string = "proxy_settings.test_url")]
    TestUrl,
    #[strum(to_string = "proxy_settings.test_timeout")]
    TestTimeout,
    #[strum(to_string = "proxy_settings.threshold")]
    Threshold,
    #[strum(to_string = "proxy_settings.auto_terminate")]
    AutoTerminateConnections,
}

impl ProxySettingField {
    pub fn next(&self) -> Self {
        match self {
            ProxySettingField::TestUrl => ProxySettingField::TestTimeout,
            ProxySettingField::TestTimeout => ProxySettingField::Threshold,
            ProxySettingField::Threshold => ProxySettingField::AutoTerminateConnections,
            ProxySettingField::AutoTerminateConnections => ProxySettingField::TestUrl,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            ProxySettingField::TestUrl => ProxySettingField::AutoTerminateConnections,
            ProxySettingField::TestTimeout => ProxySettingField::TestUrl,
            ProxySettingField::Threshold => ProxySettingField::TestTimeout,
            ProxySettingField::AutoTerminateConnections => ProxySettingField::Threshold,
        }
    }

    pub fn value(&self, setting: &ProxySetting) -> String {
        match self {
            ProxySettingField::TestUrl => setting.test_url.clone(),
            ProxySettingField::TestTimeout => setting.test_timeout.to_string(),
            ProxySettingField::Threshold => setting.latency_threshold.to_string(),
            ProxySettingField::AutoTerminateConnections => {
                setting.auto_terminate_connections.to_string()
            }
        }
    }
}

#[derive(Debug)]
pub struct ProxySettingComponent {
    action_tx: UnboundedSender<Action>,
    setting: StoreRef<ProxySetting>,

    show: bool,
    focused: ProxySettingField,
    input: Input,
    error: Option<&'static str>,
}

impl ProxySettingComponent {
    pub fn new(ctx: &ComponentContext) -> Result<Self> {
        let stores = &ctx.stores;
        let initial = ctx.config.proxy_setting.clone();
        let shared_store = stores.get_or_register(|| Ok(initial))?;

        Ok(Self {
            action_tx: ctx.actions.clone(),
            setting: shared_store,

            show: Default::default(),
            focused: Default::default(),
            input: Default::default(),
            error: Default::default(),
        })
    }

    fn show(&mut self) {
        self.show = true;
        self.focused = ProxySettingField::default();
        self.input = self.setting.read(|setting| self.focused.value(setting)).into();
        self.error = None;
    }

    fn hide(&mut self) {
        self.show = false;
        self.input.reset();
        self.error = None;
    }

    fn submit(&self) -> Result<(), &'static str> {
        let input = self.input.value().trim();

        match self.focused {
            ProxySettingField::TestUrl => {
                ProxySetting::validate_test_url(input).map_err(|error| error.message_key())?;
                self.setting.update(|setting| setting.test_url = input.into());
                Ok(())
            }

            ProxySettingField::TestTimeout => {
                let timeout = input
                    .parse::<usize>()
                    .ok()
                    .and_then(NonZeroUsize::new)
                    .ok_or("proxy_settings.timeout_invalid")?;
                ProxySetting::validate_test_timeout(timeout)
                    .map_err(|error| error.message_key())?;
                self.setting.update(|setting| setting.test_timeout = timeout);
                Ok(())
            }

            ProxySettingField::Threshold => {
                let threshold = input
                    .parse::<LatencyThreshold>()
                    .map_err(|_| "proxy_settings.threshold_invalid")?;
                ProxySetting::validate_latency_threshold(threshold)
                    .map_err(|error| error.message_key())?;
                self.setting.update(|setting| setting.latency_threshold = threshold);
                Ok(())
            }

            ProxySettingField::AutoTerminateConnections => {
                // TODO support "true"/"false" or "1"/"0"
                let enabled =
                    input.parse::<bool>().map_err(|_| "proxy_settings.auto_terminate_invalid")?;
                self.setting.update(|setting| setting.auto_terminate_connections = enabled);
                Ok(())
            }
        }
    }

    fn next(&mut self) {
        self.error = self.submit().err();
        if self.error.is_some() {
            return;
        }
        self.focused = self.focused.next();
        self.input = self.setting.read(|setting| self.focused.value(setting)).into();
    }

    fn prev(&mut self) {
        self.error = self.submit().err();
        if self.error.is_some() {
            return;
        }
        self.focused = self.focused.prev();
        self.input = self.setting.read(|setting| self.focused.value(setting)).into();
    }

    fn render_settings(&self, frame: &mut Frame, mut area: Rect) {
        area.height = LINE_HEIGHT;

        for field in ProxySettingField::iter() {
            let focused = self.focused == field;
            let (border_color, val) = if focused {
                (Color::Cyan, Cow::from(self.input.value()))
            } else {
                (Color::DarkGray, self.setting.read(|setting| field.value(setting)).into())
            };
            let field_label = field.to_string();
            let block = Block::bordered()
                .title(rust_i18n::t!(field_label.as_str()).into_owned())
                .border_type(BorderType::Rounded)
                .border_style(border_color);
            let line = Line::raw(val);
            let paragraph = Paragraph::new(line).block(block);
            frame.render_widget(paragraph, area);
            if focused {
                frame.set_cursor_position((
                    area.x + self.input.visual_cursor() as u16 + 1,
                    area.y + 1,
                ));
            }
            area.y += LINE_HEIGHT;
        }
    }
}

impl PopupComponent for ProxySettingComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::ProxySetting
    }
}

impl Component for ProxySettingComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        vec![
            Shortcut::new(vec![Fragment::key("Esc"), Fragment::label("shortcuts.cancel").hidden()]),
            Shortcut::key_label(key::ENTER, "shortcuts.confirm"),
            Shortcut::new(vec![
                Fragment::key(key::SHIFT_TAB),
                Fragment::label("shortcuts.nav").compact_sep("/"),
                Fragment::key(key::TAB),
            ]),
            Shortcut::new(vec![
                Fragment::key(key::left_with_ctrl()).compact(key::left_or_right()),
                Fragment::label("shortcuts.move"),
                Fragment::key(key::right_with_ctrl()).hidden(),
            ]),
            Shortcut::new(vec![
                Fragment::key("Back/C-Back").compact("Back/Del"),
                Fragment::label("shortcuts.delete").hidden(),
                Fragment::key("Del/C-Del").hidden(),
            ]),
            Shortcut::new(vec![
                Fragment::key("Home"),
                Fragment::label("shortcuts.jump").compact_sep("/"),
                Fragment::key("End"),
            ]),
        ]
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        match key.code {
            KeyCode::Esc => {
                self.hide();
                return Ok(Some(self.close_action()));
            }
            KeyCode::Tab => self.next(),
            KeyCode::BackTab => self.prev(),
            KeyCode::Enter => {
                self.error = self.submit().err();
                if self.error.is_none() {
                    self.hide();
                    self.action_tx.send(Action::ProxySettingChanged)?;
                    return Ok(Some(self.close_action()));
                }
            }
            _ => {
                if let Some(req) = input_request(key) {
                    let _ = self.input.handle(req);
                }
            }
        }

        Ok(None)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if matches!(action, Action::ProxySetting) {
            self.show();
        }

        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        if !self.show {
            return Ok(());
        }

        let area = popup_area(frame, area, Constraint::Percentage(80), Constraint::Percentage(80));

        let style = if self.error.is_some() { Color::LightRed } else { Color::LightBlue };
        let error_title = self.error.map(|error| {
            let decoration_width =
                Span::raw(BOTTOM_TITLE_LEFT).width() + Span::raw(BOTTOM_TITLE_RIGHT).width();
            let width = usize::from(area.width.saturating_sub(2)).saturating_sub(decoration_width);
            ellipsize(&rust_i18n::t!(error), width).into_owned()
        });
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(style)
            .title(top_title_line("titles.proxy_settings", Style::default()));
        let block = match error_title {
            Some(message) => block.title_bottom(bottom_title_line_text(message, style)),
            None => block,
        };
        let content_area = block.inner(area);
        frame.render_widget(block, area);
        self.render_settings(frame, content_area);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::hub::StoreHub;

    #[test]
    fn q_is_typed_instead_of_closing_proxy_settings() {
        let stores = StoreHub::default();
        stores.register(ProxySetting::default()).unwrap();
        let mut component = ProxySettingComponent {
            show: true,
            ..ProxySettingComponent::new(&ComponentContext::test_ctx()).unwrap()
        };
        component.setting = stores.get::<ProxySetting>().unwrap();

        let action = component.handle_key_event(KeyEvent::from(KeyCode::Char('q'))).unwrap();

        assert!(action.is_none());
        assert!(component.show);
        assert_eq!(component.input.value(), "q");
    }
}
