use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::prelude::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row, Table, TableState};
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, error, info};

use crate::api::Api;
use crate::app::action::Action;
use crate::components::{ComponentContext, FocusTarget, SubTabComponent};
use crate::shortcut;
use crate::store::rules::{RULE_PROVIDER_COLS, RuleProviders};
use crate::ui::render::RenderRequester;
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::Shortcut;
use crate::ui::status::{Status, StatusWidget};
use crate::utils::columns::filter_placeholder;
use crate::utils::filter::FilterPattern;

pub struct RuleProvidersComponent {
    api: Arc<Api>,
    action_tx: UnboundedSender<Action>,
    render_requester: RenderRequester,

    store: Arc<RuleProviders>,
    filter_pattern_changed: bool,
    filter_pattern: Arc<Mutex<Option<FilterPattern>>>,

    navigator: ScrollableNavigator,
    table_state: TableState,

    loading: Arc<AtomicBool>,
    throbber: ThrobberState,
    pending_update: Arc<RwLock<HashMap<String, usize>>>,
}

impl RuleProvidersComponent {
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
            pending_update: Default::default(),
        }
    }

    fn recompute_view(&mut self) {
        let filter_pattern = self.filter_pattern.lock().unwrap();
        self.store.compute_view(filter_pattern.as_ref());
        self.filter_pattern_changed = false;
    }

    fn load_rule_providers(&mut self) -> Result<()> {
        info!("Loading rule providers");
        let api = Arc::clone(&self.api);
        let store = Arc::clone(&self.store);
        let filter_pattern = Arc::clone(&self.filter_pattern);
        let loading = Arc::clone(&self.loading);
        let render_requester = self.render_requester.clone();
        loading.store(true, Ordering::Relaxed);

        tokio::task::Builder::new().name("log-loader").spawn(async move {
            Self::refresh_rule_providers(&api, &store, &filter_pattern).await;
            loading.store(false, Ordering::Relaxed);
            render_requester.request_render();
        })?;

        Ok(())
    }

    /// Update rule providers. Safe to call during loading as it uses internal counters.
    fn update_rule_providers(&mut self) {
        let names = self.collect_update_names();
        if names.is_empty() {
            return;
        }
        debug!("updating rule providers: {:?}", names);

        let api = Arc::clone(&self.api);
        let store = Arc::clone(&self.store);
        let filter_pattern = Arc::clone(&self.filter_pattern);
        let pending_update = Arc::clone(&self.pending_update);
        let render_requester = self.render_requester.clone();
        // update counter
        {
            let mut guard = pending_update.write().unwrap();
            names.iter().for_each(|name| *guard.entry(name.clone()).or_insert(0) += 1);
        }

        tokio::spawn(async move {
            // update
            for name in names.iter() {
                if let Err(e) = api.update_rule_provider(name).await {
                    error!(error = ?e, provider = name, "update rule provider failed");
                }
                {
                    let mut guard = pending_update.write().unwrap();
                    if let Some(entry) = guard.get_mut(name) {
                        *entry = entry.saturating_sub(1);
                        if *entry == 0 {
                            guard.remove(name);
                        }
                    }
                }
                render_requester.request_render();
            }

            // refresh providers
            Self::refresh_rule_providers(&api, &store, &filter_pattern).await;
            render_requester.request_render();
        });
    }

    async fn refresh_rule_providers(
        api: &Api,
        store: &RuleProviders,
        filter_pattern: &Mutex<Option<FilterPattern>>,
    ) {
        match api.get_rule_providers().await {
            Ok(providers) => {
                store.push(providers);
                let filter_pattern = filter_pattern.lock().unwrap();
                store.compute_view(filter_pattern.as_ref());
            }
            Err(e) => error!(error = ?e, "Failed to get rule providers"),
        }
    }

    fn collect_update_names(&self) -> Vec<String> {
        if let Some(idx) = self.navigator.focused {
            debug!("updating rule provider at index {}", idx);
            vec![self.store.with_view(|records| records[idx].name.clone())]
        } else {
            debug!("updating all visible rule providers");
            self.store.with_view(|records| {
                records
                    .get(self.navigator.scroller.pos()..self.navigator.scroller.end_pos())
                    .into_iter()
                    .flatten()
                    .map(|r| r.name.clone())
                    .collect()
            })
        }
    }

    fn is_busy(&self) -> bool {
        self.loading.load(Ordering::Relaxed)
            || !self.pending_update.read().map(|m| m.is_empty()).unwrap_or(true)
    }

    fn render_table(&mut self, frame: &mut Frame, area: Rect) {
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

        let header = RULE_PROVIDER_COLS
            .iter()
            .map(|def| def.col.title)
            .map(|title| Cell::from(crate::i18n::column_title(title)).bold())
            .collect::<Row>()
            .height(1)
            .bottom_margin(1);
        let selected_row_style = Style::default().add_modifier(Modifier::REVERSED).fg(Color::Cyan);

        let rows: Vec<Row> = records
            .iter()
            .map(|item| {
                Row::new(RULE_PROVIDER_COLS.iter().map(|def| (def.col.accessor)(item))).height(1u16)
            })
            .collect();
        let table = Table::new(rows, RULE_PROVIDER_COLS.iter().map(|def| def.constraint))
            .header(header)
            .column_spacing(2)
            .row_highlight_style(selected_row_style);

        frame.render_stateful_widget(table, area, &mut self.table_state);
    }
}

impl Drop for RuleProvidersComponent {
    fn drop(&mut self) {
        info!("`RuleProvidersComponent` dropped, background task cancelled");
    }
}

impl SubTabComponent for RuleProvidersComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        vec![super::navigation_shortcut(), shortcut!("refresh", 0), shortcut!("update", 0)]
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
        let status = if self.loading.load(Ordering::Relaxed) {
            Some(Status::Loading)
        } else if !self.pending_update.read().map(|m| m.is_empty()).unwrap_or(true) {
            Some(Status::Updating)
        } else {
            None
        };
        if let Some(status) = status {
            line.spans.push(Span::raw(" "));
            line.spans.extend(StatusWidget::new(status).line(&self.throbber).spans);
        }
        Some(line)
    }

    fn start(&mut self) -> Result<()> {
        self.load_rule_providers()
    }

    fn activate(&mut self) -> Result<Option<Action>> {
        let pattern =
            self.filter_pattern.lock().unwrap().as_ref().map(|pattern| pattern.raw().into());
        debug!("activate subtab, current filter pattern={pattern:?}");
        self.action_tx.send(Action::FilterPlaceholder(filter_placeholder(
            RULE_PROVIDER_COLS.iter().map(|col| &col.col),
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
            KeyCode::Char('r') => self.load_rule_providers()?,
            KeyCode::Char('u') => self.update_rule_providers(),
            _ => (),
        };

        Ok(None)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::CoreStateChanged => self.load_rule_providers()?,
            Action::Tick => {
                if self.filter_pattern_changed {
                    debug!("handle Action::Tick, recompute rule providers view");
                    self.recompute_view();
                }
                if self.is_busy() {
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
        self.render_table(frame, area);
        self.navigator.render(frame, Rect::new(area.right(), area.y, 1, area.height));

        Ok(())
    }
}
