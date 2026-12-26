use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use indexmap::IndexMap;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::prelude::{Color, Modifier, Style};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row, Table, TableState};
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, error, info, warn};

use crate::api::Api;
use crate::app::action::Action;
use crate::components::{ComponentContext, FocusTarget, SubTabComponent};
use crate::models::Rule;
use crate::shortcut;
use crate::store::rules::{RULE_COLS, Rules};
use crate::ui::render::RenderRequester;
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::Shortcut;
use crate::ui::status::{Status, StatusWidget};
use crate::utils::columns::filter_placeholder;
use crate::utils::filter::FilterPattern;

pub struct RuleListComponent {
    api: Arc<Api>,
    action_tx: UnboundedSender<Action>,
    render_requester: RenderRequester,

    store: Arc<Rules>,
    filter_pattern_changed: bool,
    filter_pattern: Arc<Mutex<Option<FilterPattern>>>,

    navigator: ScrollableNavigator,
    table_state: TableState,

    loading: Arc<AtomicBool>,
    throbber: ThrobberState,
}

impl RuleListComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        Self {
            api: Arc::clone(&ctx.api),
            action_tx: ctx.actions.clone(),
            render_requester: ctx.render.clone(),

            store: Default::default(),
            filter_pattern_changed: Default::default(),
            filter_pattern: Default::default(),
            navigator: Default::default(),
            table_state: Default::default(),
            loading: Default::default(),
            throbber: Default::default(),
        }
    }

    fn recompute_view(&mut self) {
        let filter_pattern = self.filter_pattern.lock().unwrap();
        self.store.compute_view(filter_pattern.as_ref());
        self.filter_pattern_changed = false;
    }

    fn load_rules(&mut self) -> Result<()> {
        info!("Loading rules");
        let api = Arc::clone(&self.api);
        let store = Arc::clone(&self.store);
        let filter_pattern = Arc::clone(&self.filter_pattern);
        let loading = Arc::clone(&self.loading);
        let render_requester = self.render_requester.clone();
        loading.store(true, Ordering::Relaxed);

        tokio::task::Builder::new().name("rule-loader").spawn(async move {
            Self::refresh_rules(&api, &store, &filter_pattern).await;
            loading.store(false, Ordering::Relaxed);
            render_requester.request_render();
        })?;

        Ok(())
    }

    async fn refresh_rules(
        api: &Api,
        store: &Arc<Rules>,
        filter_pattern: &Arc<Mutex<Option<FilterPattern>>>,
    ) {
        match api.get_rules().await {
            Ok(rules) => {
                store.push(rules);
                // initial view
                let filter_pattern = filter_pattern.lock().unwrap();
                store.compute_view(filter_pattern.as_ref());
            }
            Err(e) => error!(error = ?e, "Failed to get rules"),
        }
    }

    fn toggle_disabled(&mut self) {
        fn toggle(rule: &Rule) {
            rule.disable_state
                .store(!rule.disable_state.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        if !self.store.supports_disable() {
            warn!(
                meta_version_required = ">= v1.19.19",
                upstream_pr = 2502,
                "Rule disabling is not supported by the current rule model"
            );
            return;
        }
        if let Some(idx) = self.navigator.focused {
            debug!("Toggling rule disabled state at index {}", idx);
            self.store.with_view(|records| toggle(&records[idx]))
        } else {
            debug!("Toggling all rule disabled state.");
            self.store.with_view(|records| {
                for record in records {
                    toggle(record);
                }
            });
        }
    }

    fn collect_disabled_changes(&self) -> IndexMap<usize, bool> {
        let mut state: IndexMap<usize, bool> = IndexMap::new();
        self.store.with_view(|records| {
            for r in records {
                if let (Some(index), Some(extra)) = (r.index, r.extra.as_ref()) {
                    let ui = r.disable_state.load(Ordering::Relaxed);
                    if ui != extra.disabled {
                        state.insert(index, ui);
                    }
                }
            }
        });
        state
    }

    /// Submits rules' disabled state changes to the API.
    ///
    /// Skips the submission if a loading process is already in progress to avoid
    /// state conflicts, without showing a popup alert for now.
    fn submit_disabled_changes(&mut self) -> Result<()> {
        if self.loading.load(Ordering::Relaxed) {
            warn!("Rule operations are in progress, disabled change submission is skipped");
            return Ok(());
        }

        if !self.store.supports_disable() {
            warn!(
                meta_version_required = ">= v1.19.19",
                upstream_pr = 2502,
                "Rule disabling is not supported by the current rule model"
            );
            return Ok(());
        }
        let changes = self.collect_disabled_changes();
        info!("Submitting disabled rule changes: {:?}", changes);
        if changes.is_empty() {
            return Ok(());
        }

        let api = Arc::clone(&self.api);
        let store = Arc::clone(&self.store);
        let filter_pattern = Arc::clone(&self.filter_pattern);
        let loading = Arc::clone(&self.loading);
        loading.store(true, Ordering::Relaxed);
        let action_tx = self.action_tx.clone();
        let render_requester = self.render_requester.clone();

        tokio::task::Builder::new().name("rule-disabled-change-submitter").spawn(async move {
            match api.update_rules_disabled_state(changes).await {
                Ok(_) => {
                    info!("Successfully submit disabled rule changes");
                    Self::refresh_rules(&api, &store, &filter_pattern).await;
                }
                Err(e) => {
                    error!(error = ?e, "Failed to submit disabled rule changes");
                    let _ = action_tx
                        .send(Action::Error(("actions.submit_disabled_rule_changes", e).into()));
                }
            }
            loading.store(false, Ordering::Relaxed);
            render_requester.request_render();
        })?;

        Ok(())
    }

    fn render_rules(&mut self, frame: &mut Frame, area: Rect) {
        let records = self.store.with_view(|records| {
            let len = records.len();
            self.navigator.length(len, area.height as usize);
            // NOTE: end_pos() depends on length()
            records
                .get(self.navigator.scroller.pos()..self.navigator.scroller.end_pos())
                .unwrap_or(&[])
                .to_vec()
        });

        // update table selected, which is relative position in current viewport
        *self.table_state.selected_mut() =
            self.navigator.focused.map(|v| v.saturating_sub(self.navigator.scroller.pos()));

        let header = RULE_COLS
            .iter()
            .map(|def| def.col.title)
            .map(|title| Cell::from(crate::i18n::column_title(title)).bold())
            .collect::<Row>()
            .height(1)
            .bottom_margin(1);
        let selected_row_style = Style::default().add_modifier(Modifier::REVERSED).fg(Color::Cyan);

        let rows: Vec<Row> = records
            .iter()
            .map(|item| Row::new(RULE_COLS.iter().map(|def| (def.col.accessor)(item))).height(1u16))
            .collect();
        let table = Table::new(rows, RULE_COLS.iter().map(|def| def.constraint))
            .header(header)
            .column_spacing(2)
            .row_highlight_style(selected_row_style);

        frame.render_stateful_widget(table, area, &mut self.table_state);
    }
}

impl Drop for RuleListComponent {
    fn drop(&mut self) {
        info!("`RuleListComponent` dropped, background task cancelled");
    }
}

impl SubTabComponent for RuleListComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        vec![
            super::navigation_shortcut(),
            shortcut!("refresh", 0),
            shortcut!("toggle", 0),
            shortcut!("submit", 0),
        ]
    }

    fn status_title(&self) -> Option<Line<'static>> {
        let count = self.store.with_view(|records| records.len());
        let focused = self.navigator.focused.map(|index| index + 1);
        let mut line = Line::from(vec![
            Span::raw("("),
            Span::styled(focused.map_or("-".into(), |index| index.to_string()), Color::LightCyan),
            Span::raw("/"),
            Span::styled(count.to_string(), Color::Cyan),
            Span::raw(")"),
        ]);
        if self.loading.load(Ordering::Relaxed) {
            line.spans.push(Span::raw(" "));
            line.spans.extend(StatusWidget::new(Status::Loading).line(&self.throbber).spans);
        }
        Some(line)
    }

    fn start(&mut self) -> Result<()> {
        self.load_rules()
    }

    fn activate(&mut self) -> Result<Option<Action>> {
        let pattern =
            self.filter_pattern.lock().unwrap().as_ref().map(|pattern| pattern.raw().into());
        debug!("activate subtab, current filter pattern={pattern:?}");
        self.action_tx.send(Action::FilterPlaceholder(filter_placeholder(
            RULE_COLS.iter().map(|col| &col.col),
        )))?;
        Ok(Some(Action::FilterSet(pattern)))
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        if self.navigator.handle_key_event(false, key).is_consumed() {
            return Ok(None);
        }
        match key.code {
            KeyCode::Esc => self.navigator.focused = None,
            KeyCode::Char('f') => return Ok(Some(Action::Focus(FocusTarget::Filter))),
            KeyCode::Char('r') => self.load_rules()?,
            KeyCode::Char('t') => self.toggle_disabled(),
            KeyCode::Char('s') => self.submit_disabled_changes()?,
            _ => (),
        };

        Ok(None)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::CoreStateChanged => self.load_rules()?,
            Action::Tick => {
                if self.filter_pattern_changed {
                    debug!("handle Action::Tick, recompute rules view");
                    self.recompute_view();
                }
                if self.loading.load(Ordering::Relaxed) {
                    self.throbber.calc_next();
                }
            }
            Action::LanguageChanged(_) => self.recompute_view(),
            Action::FilterChanged(pattern) => {
                debug!("handle Action::FilterChanged, got pattern={pattern:?}");
                *self.filter_pattern.lock().unwrap() = pattern.and_then(FilterPattern::new);
                self.filter_pattern_changed = true;
            }

            _ => {}
        }

        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        self.render_rules(frame, area);
        self.navigator.render(frame, Rect::new(area.right(), area.y, 1, area.height));

        Ok(())
    }
}
