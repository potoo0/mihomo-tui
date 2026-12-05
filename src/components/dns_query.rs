use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::prelude::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph, Row, Table, TableState};
use strum::VariantArray;
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;
use tui_input::Input;
use unicode_segmentation::UnicodeSegmentation;

use crate::api::Api;
use crate::app::action::Action;
use crate::components::{Component, ComponentContext, HORIZ_STEP, PopupComponent, PopupId};
use crate::models::dns::{DnsAnswer, DnsQueryRequest, DnsQueryResponse, DnsRecordType};
use crate::ui::input::{KeyOutcome, input_request};
use crate::ui::layout::{padded_title, popup_area, top_title_line};
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::status::{Status, StatusWidget};
use crate::ui::symbols::{arrow, key};

const FORM_HEIGHT: u16 = 3;
const STATUS_HEIGHT: u16 = 1;

type QueryResult = std::result::Result<DnsQueryResponse, String>;

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
enum FocusedField {
    #[default]
    Type,
    Name,
    Answers,
}

impl FocusedField {
    fn next(self) -> Self {
        match self {
            Self::Type => Self::Name,
            Self::Name => Self::Answers,
            Self::Answers => Self::Type,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Type => Self::Answers,
            Self::Name => Self::Type,
            Self::Answers => Self::Name,
        }
    }
}

pub struct DnsQueryComponent {
    api: Arc<Api>,
    action_tx: UnboundedSender<Action>,

    show: bool,
    focused: FocusedField,
    input: Input,
    record_type_index: usize,

    error: Option<String>,
    answers: Vec<DnsAnswer>,
    result_rx: Option<oneshot::Receiver<QueryResult>>,
    navigator: ScrollableNavigator,
    table_state: TableState,
    answer_horiz_offset: usize,

    loading: Arc<AtomicBool>,
    throbber: ThrobberState,
}

impl DnsQueryComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        Self {
            api: Arc::clone(&ctx.api),
            action_tx: ctx.actions.clone(),

            show: Default::default(),
            focused: Default::default(),
            input: Default::default(),
            record_type_index: Default::default(),
            error: Default::default(),
            answers: Default::default(),
            result_rx: Default::default(),
            navigator: Default::default(),
            table_state: Default::default(),
            answer_horiz_offset: Default::default(),
            loading: Default::default(),
            throbber: Default::default(),
        }
    }

    pub fn show(&mut self) {
        self.show = true;
        self.set_focused(FocusedField::Type);
    }

    pub fn hide(&mut self) {
        self.show = false;
        self.result_rx = None;
        self.loading.store(false, Ordering::Relaxed);

        self.reset_answers();
        self.answers.shrink_to_fit();
    }

    fn reset_table_state(&mut self) {
        self.navigator = Default::default();
        self.table_state = Default::default();
        self.answer_horiz_offset = 0;
    }

    fn reset_answers(&mut self) {
        self.answers.clear();
        self.error = None;
        self.reset_table_state();
    }

    fn finish_query(&mut self) {
        self.loading.store(false, Ordering::Relaxed);
        self.result_rx = None;
    }

    fn current_record_type(&self) -> DnsRecordType {
        DnsRecordType::VARIANTS.get(self.record_type_index).copied().unwrap_or(DnsRecordType::A)
    }

    fn next_record_type(&mut self) {
        let len = DnsRecordType::VARIANTS.len();
        if len > 0 {
            self.record_type_index = (self.record_type_index + 1) % len;
        }
    }

    fn prev_record_type(&mut self) {
        let len = DnsRecordType::VARIANTS.len();
        if len > 0 {
            self.record_type_index = self.record_type_index.checked_sub(1).unwrap_or(len - 1);
        }
    }

    fn set_focused(&mut self, focused: FocusedField) {
        if self.focused == focused {
            return;
        }

        self.focused = focused;
        let _ = self.action_tx.send(Action::Shortcuts(self.shortcuts()));
    }

    fn scrolled_answer_data<'a>(&self, data: &'a str) -> Cow<'a, str> {
        if self.answer_horiz_offset == 0 {
            Cow::Borrowed(data)
        } else {
            data.graphemes(true).skip(self.answer_horiz_offset).collect()
        }
    }

    fn query(&mut self) {
        if self.loading.load(Ordering::Relaxed) {
            return;
        }

        let name = self.input.value().trim();
        if name.is_empty() {
            self.error = Some("dns.name_required".into());
            return;
        }

        let api = Arc::clone(&self.api);

        let req = DnsQueryRequest { name: name.to_owned(), r#type: self.current_record_type() };
        let (tx, rx) = oneshot::channel();
        let action_tx = self.action_tx.clone();
        self.result_rx = Some(rx);
        self.reset_answers();
        self.loading.store(true, Ordering::Relaxed);

        tokio::task::Builder::new()
            .name("dns-query")
            .spawn(async move {
                let result = api.query_dns(&req).await.map_err(|err| err.to_string());
                if tx.send(result).is_ok() {
                    let _ = action_tx.send(Action::DnsQueryResultReady);
                }
            })
            .unwrap();
    }

    fn poll_result(&mut self) {
        let Some(rx) = &mut self.result_rx else {
            return;
        };

        match rx.try_recv() {
            Ok(Ok(response)) => {
                self.answers = response.answer;
                self.error = None;
                self.reset_table_state();
                self.finish_query();
            }
            Ok(Err(err)) => {
                self.reset_answers();
                self.error = Some(err);
                self.finish_query();
            }
            Err(oneshot::error::TryRecvError::Empty) => {}
            Err(oneshot::error::TryRecvError::Closed) => {
                self.error = Some("dns.task_stopped".into());
                self.finish_query();
            }
        }
    }

    fn handle_focused_key_event(&mut self, key: KeyEvent) -> KeyOutcome {
        match self.focused {
            FocusedField::Type => match key.code {
                KeyCode::Left => self.prev_record_type(),
                KeyCode::Right => self.next_record_type(),
                _ => return KeyOutcome::Ignored,
            },
            FocusedField::Name => {
                let Some(req) = input_request(key) else {
                    return KeyOutcome::Ignored;
                };
                let _ = self.input.handle(req);
            }
            FocusedField::Answers => match key.code {
                KeyCode::Left => {
                    self.answer_horiz_offset = self.answer_horiz_offset.saturating_sub(HORIZ_STEP);
                }
                KeyCode::Right => {
                    self.answer_horiz_offset = self.answer_horiz_offset.saturating_add(HORIZ_STEP);
                }
                _ => return self.navigator.handle_key_event(false, key),
            },
        }

        KeyOutcome::Consumed
    }

    fn render_throbber(&mut self, frame: &mut Frame, area: Rect) {
        if !self.loading.load(Ordering::Relaxed) {
            return;
        }
        frame.render_stateful_widget(StatusWidget::new(Status::Querying), area, &mut self.throbber);
    }

    fn render_form(&self, frame: &mut Frame, area: Rect) {
        let [type_area, name_area] =
            Layout::horizontal([Constraint::Length(18), Constraint::Min(10)])
                .spacing(2)
                .areas(area);
        // render type
        let type_style = if self.focused == FocusedField::Type {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default()
        };
        let record_type = self.current_record_type();
        let type_line = Line::from(vec![
            Span::styled("< ", Style::default().fg(Color::DarkGray)),
            Span::styled(record_type.as_ref(), Style::default().fg(Color::LightCyan).bold()),
            Span::styled(" >", Style::default().fg(Color::DarkGray)),
        ]);
        let type_widget = Paragraph::new(type_line).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(type_style)
                .title(padded_title(rust_i18n::t!("dns.type_title"))),
        );
        frame.render_widget(type_widget, type_area);

        // render name input box
        let name_style = if self.focused == FocusedField::Name {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default()
        };
        let name_width = name_area.width.saturating_sub(2) as usize;
        let name_scroll = self.input.visual_scroll(name_width);
        let name = Paragraph::new(self.input.value()).scroll((0, name_scroll as u16)).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(name_style)
                .title(padded_title(rust_i18n::t!("dns.name_title"))),
        );
        frame.render_widget(name, name_area);
        if self.focused == FocusedField::Name {
            let x = self.input.visual_cursor().max(name_scroll) - name_scroll + 1;
            frame.set_cursor_position((name_area.x + x as u16, name_area.y + 1));
        }
    }

    fn render_status(&self, frame: &mut Frame, area: Rect) {
        if let Some(error) = &self.error {
            let line = Line::from(Span::styled(
                rust_i18n::t!(error.as_str()),
                Style::default().fg(Color::Red),
            ));
            frame.render_widget(Paragraph::new(line), area);
        }
    }

    fn render_answers(&mut self, frame: &mut Frame, area: Rect) {
        let focused = self.focused == FocusedField::Answers;
        let block_style = if focused { Style::default().fg(Color::Cyan) } else { Style::default() };
        let title = rust_i18n::t!("dns.answers", count = self.answers.len());
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(block_style)
            .title(padded_title(title));
        let viewport_len = area.height.saturating_sub(4) as usize;
        self.navigator.length(self.answers.len(), viewport_len);
        let records = self
            .answers
            .get(self.navigator.scroller.pos()..self.navigator.scroller.end_pos())
            .unwrap_or(&[]);
        *self.table_state.selected_mut() =
            self.navigator.focused.map(|v| v.saturating_sub(self.navigator.scroller.pos()));

        if self.answers.is_empty() && !self.loading.load(Ordering::Relaxed) {
            let message = if self.error.is_some() { "" } else { "dns.no_answers" };
            frame.render_widget(Paragraph::new(rust_i18n::t!(message)).block(block), area);
            return;
        }

        let header = Row::new([rust_i18n::t!("dns.name_column"), rust_i18n::t!("dns.data_column")])
            .height(1)
            .bottom_margin(1)
            .style(Style::default().add_modifier(Modifier::BOLD));
        let rows = records.iter().map(|answer| {
            Row::new([Cow::Borrowed(answer.name.as_str()), self.scrolled_answer_data(&answer.data)])
        });
        let selected_row_style = Style::default().add_modifier(Modifier::REVERSED).fg(Color::Cyan);
        let table = Table::new(rows, [Constraint::Percentage(50), Constraint::Percentage(50)])
            .block(block)
            .header(header)
            .column_spacing(2)
            .row_highlight_style(selected_row_style);
        frame.render_stateful_widget(table, area, &mut self.table_state);
        self.navigator.render(frame, area);
    }

    fn render(&mut self, frame: &mut Frame, area: Rect) {
        let chunks = Layout::vertical([
            Constraint::Length(FORM_HEIGHT),
            Constraint::Length(STATUS_HEIGHT),
            Constraint::Min(3),
        ])
        .split(area);
        self.render_form(frame, chunks[0]);
        self.render_status(frame, chunks[1]);
        self.render_answers(frame, chunks[2]);
    }
}

impl PopupComponent for DnsQueryComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::DnsQuery
    }
}

impl Component for DnsQueryComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        let mut shortcuts = Vec::with_capacity(4);
        shortcuts.extend(vec![
            Shortcut::new(vec![Fragment::key("Esc")]),
            Shortcut::new(vec![
                Fragment::key(key::SHIFT_TAB),
                Fragment::label("shortcuts.focus"),
                Fragment::key(key::TAB),
            ]),
            Shortcut::key_label(key::ENTER, "shortcuts.query"),
        ]);
        match self.focused {
            FocusedField::Type => shortcuts.push(Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::label("shortcuts.type"),
                Fragment::key(arrow::RIGHT),
            ])),
            FocusedField::Name => shortcuts.push(Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::label("shortcuts.cursor"),
                Fragment::key(arrow::RIGHT),
            ])),
            FocusedField::Answers => shortcuts.push(Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::sep("/"),
                Fragment::key(arrow::UP),
                Fragment::sep("/"),
                Fragment::key("PgUp").compact("PU"),
                Fragment::sep("/"),
                Fragment::key("g"),
                Fragment::label("shortcuts.nav").compact_sep("/"),
                Fragment::key("G"),
                Fragment::sep("/"),
                Fragment::key("PgDn").compact("PD"),
                Fragment::sep("/"),
                Fragment::key(arrow::DOWN),
                Fragment::sep("/"),
                Fragment::key(arrow::RIGHT),
            ])),
        }

        shortcuts
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        if self.handle_focused_key_event(key).is_consumed() {
            return Ok(None);
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.hide();
                return Ok(Some(self.close_action()));
            }
            KeyCode::Tab => self.set_focused(self.focused.next()),
            KeyCode::BackTab => self.set_focused(self.focused.prev()),
            KeyCode::Enter => self.query(),
            _ => (),
        }

        Ok(None)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::DnsQuery => self.show(),
            Action::DnsQueryResultReady => self.poll_result(),
            Action::Tick if self.loading.load(Ordering::Relaxed) => self.throbber.calc_next(),
            _ => (),
        }

        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        if !self.show {
            return Ok(());
        }

        let area = popup_area(frame, area, Constraint::Percentage(80), Constraint::Percentage(80));

        let border = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Color::LightBlue)
            .title(top_title_line("titles.dns_query", Style::default()))
            .padding(Padding::symmetric(2, 1));
        let content_area = border.inner(area);
        frame.render_widget(border, area);
        self.render_throbber(frame, area);

        self.render(frame, content_area);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyModifiers;
    use tokio::sync::mpsc::unbounded_channel;

    use super::*;
    use crate::components::FocusTarget;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn restoring_focus_preserves_the_active_input_field() {
        let mut component = DnsQueryComponent::new(&ComponentContext::test_ctx());
        component.update(Action::DnsQuery).unwrap();
        component.handle_key_event(key(KeyCode::Tab)).unwrap();
        assert_eq!(component.focused, FocusedField::Name);

        component.update(Action::Focus(FocusTarget::Popup(component.popup_id()))).unwrap();

        assert!(component.show);
        assert_eq!(component.focused, FocusedField::Name);
    }

    #[test]
    fn shortcuts_follow_focused_field() {
        let mut component = DnsQueryComponent::new(&ComponentContext::test_ctx());

        assert_eq!(
            component.shortcuts()[3],
            Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::label("shortcuts.type"),
                Fragment::key(arrow::RIGHT)
            ])
        );

        component.set_focused(FocusedField::Name);
        assert_eq!(
            component.shortcuts()[3],
            Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::label("shortcuts.cursor"),
                Fragment::key(arrow::RIGHT)
            ])
        );

        component.set_focused(FocusedField::Answers);
        assert_eq!(
            component.shortcuts()[3],
            Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::sep("/"),
                Fragment::key(arrow::UP),
                Fragment::sep("/"),
                Fragment::key("PgUp").compact("PU"),
                Fragment::sep("/"),
                Fragment::key("g"),
                Fragment::label("shortcuts.nav").compact_sep("/"),
                Fragment::key("G"),
                Fragment::sep("/"),
                Fragment::key("PgDn").compact("PD"),
                Fragment::sep("/"),
                Fragment::key(arrow::DOWN),
                Fragment::sep("/"),
                Fragment::key(arrow::RIGHT),
            ])
        );
    }

    #[test]
    fn focus_change_sends_shortcuts() {
        let mut component = DnsQueryComponent::new(&ComponentContext::test_ctx());
        let (tx, mut rx) = unbounded_channel();
        component.action_tx = tx;

        component.handle_key_event(key(KeyCode::Tab)).unwrap();

        let action = rx.try_recv().unwrap();
        let Action::Shortcuts(shortcuts) = action else {
            panic!("expected shortcuts action");
        };
        assert_eq!(
            shortcuts[3],
            Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::label("shortcuts.cursor"),
                Fragment::key(arrow::RIGHT)
            ])
        );
    }

    #[test]
    fn answers_left_right_updates_horizontal_offset() {
        let mut component = DnsQueryComponent::new(&ComponentContext::test_ctx());
        component.set_focused(FocusedField::Answers);

        assert_eq!(component.answer_horiz_offset, 0);
        component.handle_key_event(key(KeyCode::Right)).unwrap();
        assert_eq!(component.answer_horiz_offset, HORIZ_STEP);
        component.handle_key_event(key(KeyCode::Left)).unwrap();
        assert_eq!(component.answer_horiz_offset, 0);
        component.handle_key_event(key(KeyCode::Left)).unwrap();
        assert_eq!(component.answer_horiz_offset, 0);
    }

    #[test]
    fn reset_answers_resets_horizontal_offset() {
        let mut component = DnsQueryComponent {
            answer_horiz_offset: HORIZ_STEP,
            ..DnsQueryComponent::new(&ComponentContext::test_ctx())
        };

        component.reset_answers();

        assert_eq!(component.answer_horiz_offset, 0);
    }

    #[test]
    fn scrolled_answer_data_uses_graphemes() {
        let component = DnsQueryComponent {
            answer_horiz_offset: 1,
            ..DnsQueryComponent::new(&ComponentContext::test_ctx())
        };

        assert_eq!(component.scrolled_answer_data("a中b"), "中b");
    }

    #[test]
    fn result_ready_action_consumes_query_result() {
        let mut component = DnsQueryComponent::new(&ComponentContext::test_ctx());
        let (tx, rx) = oneshot::channel();
        component.result_rx = Some(rx);
        component.loading.store(true, Ordering::Relaxed);
        tx.send(Ok(DnsQueryResponse { answer: Vec::new() })).unwrap();

        component.update(Action::DnsQueryResultReady).unwrap();

        assert!(component.result_rx.is_none());
        assert!(!component.loading.load(Ordering::Relaxed));
        assert!(component.answers.is_empty());
        assert!(component.error.is_none());
    }

    #[test]
    fn releasing_popup_disconnects_pending_results_from_reopened_instance() {
        let ctx = ComponentContext::test_ctx();
        let mut component = DnsQueryComponent::new(&ctx);
        let (tx, rx) = oneshot::channel();
        component.result_rx = Some(rx);
        component.loading.store(true, Ordering::Relaxed);
        drop(component);

        let mut reopened = DnsQueryComponent::new(&ctx);
        assert!(tx.send(Ok(DnsQueryResponse { answer: Vec::new() })).is_err());
        // A queued completion notification carries no result into a new popup.
        reopened.update(Action::DnsQueryResultReady).unwrap();
        assert!(reopened.result_rx.is_none());
        assert!(!reopened.loading.load(Ordering::Relaxed));
        assert!(reopened.answers.is_empty());
    }
}
