use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use const_format::concatcp;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Tabs;
use ratatui::{Frame, symbols};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tracing::warn;

use crate::api::Api;
use crate::app::action::Action;
use crate::components::{Component, ComponentContext, ComponentId, ComponentIdentity, TABS};
use crate::config::Config;
use crate::ui::render::RenderRequester;
use crate::ui::shortcut::DEFAULT_HL_COLOR;
use crate::ui::symbols::{SUPERSCRIPT, arrow};
use crate::version_update::SharedVersionUpdateState;

const TAB_SUPERSCRIPT_WIDTH: u16 = 1;
const TAB_PADDING_WIDTH: u16 = 2;
const TAB_DIVIDER_WIDTH: u16 = 1;

const RELEASE_CHECK_INTERVAL: Duration = Duration::from_hours(12);
/// Shorter than systemd's `RestartSec`, so a Core that restarts on its own is noticed.
const CORE_PROBE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq)]
enum TabNameMode {
    Full,
    Short,
}

/// What the header knows about the Core version.
#[derive(Clone, Debug, Default, PartialEq)]
enum CoreVersion {
    #[default]
    Unknown,
    /// The last request failed, so the Core is shown as offline instead of merely unknown.
    Offline,
    Known(String),
}

impl From<CoreVersion> for Span<'static> {
    /// The version, or a red status explaining why it is unknown.
    fn from(version: CoreVersion) -> Self {
        match version {
            CoreVersion::Known(version) => version.blue(),
            CoreVersion::Offline => rust_i18n::t!("status.offline").red(),
            CoreVersion::Unknown => "-".blue(),
        }
    }
}

pub struct HeaderComponent {
    api: Arc<Api>,
    config: Arc<Config>,
    render_requester: RenderRequester,
    actions: mpsc::UnboundedSender<Action>,

    selected: usize,

    version: Arc<Mutex<CoreVersion>>,
    update_state: SharedVersionUpdateState,
    /// Wakes the release checker for a check on demand.
    refresh: Arc<Notify>,
    release_checker: Option<JoinHandle<()>>,
    core_prober: Option<JoinHandle<()>>,
}

impl HeaderComponent {
    pub fn new(ctx: &ComponentContext, update_state: SharedVersionUpdateState) -> Self {
        Self {
            api: Arc::clone(&ctx.api),
            config: Arc::clone(&ctx.config),
            render_requester: ctx.render.clone(),
            actions: ctx.actions.clone(),

            selected: Self::component_index(ComponentId::default()),
            version: Default::default(),
            update_state,
            refresh: Arc::new(Notify::new()),
            release_checker: None,
            core_prober: None,
        }
    }

    fn component_index(id: ComponentId) -> usize {
        TABS.iter().position(|c| *c == id).unwrap_or(0)
    }

    /// Keeps asking for the version, so the header shows a Core that goes offline mid-session
    /// and the other views reload once it is reachable again.
    fn start_core_prober(&mut self) -> anyhow::Result<()> {
        if self.core_prober.is_some() {
            return Ok(());
        }
        let api = Arc::clone(&self.api);
        let version = Arc::clone(&self.version);
        let actions = self.actions.clone();
        let render_requester = self.render_requester.clone();
        self.core_prober =
            Some(tokio::task::Builder::new().name("core-prober").spawn(async move {
                loop {
                    Self::probe_version(&api, &version, &actions, &render_requester).await;
                    tokio::time::sleep(CORE_PROBE_INTERVAL).await;
                }
            })?);
        Ok(())
    }

    /// Records one probe. The other views are told when the Core answers again after it did
    /// not, or after it changed its version; the first observation never counts because every
    /// view loads on its own at startup.
    async fn probe_version(
        api: &Api,
        version: &Mutex<CoreVersion>,
        actions: &mpsc::UnboundedSender<Action>,
        render_requester: &RenderRequester,
    ) {
        let (state, error) = match api.get_version().await {
            Ok(version) => (CoreVersion::Known(version.to_string()), None),
            Err(error) => (CoreVersion::Offline, Some(error)),
        };
        let mut current = version.lock().unwrap();
        let changed = *current != state;
        let reached = changed
            && !matches!(&*current, CoreVersion::Unknown)
            && matches!(state, CoreVersion::Known(_));
        *current = state;
        drop(current);
        if changed {
            render_requester.request_render();
        }
        if let (Some(error), true) = (error, changed) {
            // Only the transition is logged; every probe during the outage would repeat it.
            warn!(error = %format_args!("{error:#}"), "Failed to load version");
        }
        if reached {
            let _ = actions.send(Action::CoreStateChanged);
        }
    }

    /// Asks the release checker for a check as soon as it is idle; a request during a check
    /// runs once more after it.
    fn refresh_versions(&mut self) -> anyhow::Result<()> {
        self.start_release_checker()?;
        self.refresh.notify_one();
        Ok(())
    }

    /// Keeps the release status current: checked now, every 12 hours, and whenever
    /// [`Self::refresh_versions`] wakes the task.
    fn start_release_checker(&mut self) -> anyhow::Result<()> {
        if self.release_checker.is_some() {
            return Ok(());
        }

        let api = Arc::clone(&self.api);
        let mihomo_repo = self.config.mihomo_repo.clone();
        let update_state = self.update_state.clone();
        let render_requester = self.render_requester.clone();
        let refresh = Arc::clone(&self.refresh);
        let handle = tokio::task::Builder::new().name("release-checker").spawn(async move {
            loop {
                if let Err(e) = update_state.refresh(&api, &mihomo_repo).await {
                    warn!(error = ?e, "Failed to check release updates");
                }
                render_requester.request_render();
                tokio::select! {
                    _ = tokio::time::sleep(RELEASE_CHECK_INTERVAL) => {}
                    _ = refresh.notified() => {}
                }
            }
        })?;
        self.release_checker = Some(handle);
        Ok(())
    }

    fn build_marker() -> Span<'static> {
        concatcp!(arrow::UP, " ").light_yellow()
    }

    fn render_tab(&self, frame: &mut Frame, rect: Rect) {
        let (mode, range) = visible_tabs(rect.width, self.selected);
        let tabs: Vec<_> = TABS[range.clone()]
            .iter()
            .enumerate()
            .map(|(offset, cid)| {
                let i = range.start + offset;
                // TODO: Use proper superscript for index > 9
                vec![SUPERSCRIPT[i + 1].fg(DEFAULT_HL_COLOR), Span::raw(tab_name(*cid, mode))]
            })
            .collect();
        let tabs = Tabs::new(tabs).select(self.selected - range.start).divider("|");
        frame.render_widget(tabs, rect);
    }

    fn version_line(&self) -> Line<'static> {
        // Copy the state out so the lock is released before any rendering work.
        let version = self.version.lock().unwrap().clone();
        let availability = self.update_state.is_available();
        let mut spans = Vec::with_capacity(8);
        // mihomo core version, or why it is unknown
        spans.push("[ ".blue());
        spans.push(Span::from(version));
        spans.push(" ".blue());
        if availability.core {
            spans.push(Self::build_marker())
        }
        // version separator
        spans.push(Span::raw(concatcp!(symbols::DOT, " ")));
        // tui version
        spans.push(concatcp!(env!("CARGO_PKG_VERSION"), " ").light_cyan());
        if availability.app {
            spans.push(Self::build_marker())
        }
        spans.push("C-u".fg(DEFAULT_HL_COLOR));
        spans.push("]".blue());

        Line::from(spans).alignment(Alignment::Right)
    }
}

impl Drop for HeaderComponent {
    fn drop(&mut self) {
        if let Some(handle) = self.release_checker.take() {
            handle.abort();
        }
        if let Some(handle) = self.core_prober.take() {
            handle.abort();
        }
    }
}

impl ComponentIdentity for HeaderComponent {
    fn id(&self) -> ComponentId {
        ComponentId::Header
    }
}

impl Component for HeaderComponent {
    fn start(&mut self) -> anyhow::Result<()> {
        if let Err(e) = self.start_release_checker() {
            warn!(error = ?e, "Failed to start release checker");
        }
        self.start_core_prober()
    }

    fn update(&mut self, action: Action) -> anyhow::Result<Option<Action>> {
        match action {
            Action::RefreshVersion => self.refresh_versions()?,
            Action::TabSwitch(to) => self.selected = Self::component_index(to),
            Action::CoreVersionUpdated(version) => {
                *self.version.lock().unwrap() = CoreVersion::Known(version.to_string());
                // The Core re-executed on the new version; the prober sees no change afterwards.
                return Ok(Some(Action::CoreStateChanged));
            }
            _ => (),
        }

        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> anyhow::Result<()> {
        let indicator = Line::from(vec![
            "[L] ".fg(DEFAULT_HL_COLOR),
            Span::raw(crate::i18n::language().indicator()),
            Span::raw("  "),
        ]);
        let version = self.version_line();
        let [tabs_area, language_area, version_area] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(indicator.width() as u16),
            Constraint::Length(version.width() as u16),
        ])
        .areas(area);

        self.render_tab(frame, tabs_area);
        frame.render_widget(indicator, language_area);
        frame.render_widget(version, version_area);
        Ok(())
    }
}

fn divider_width(tab_count: usize) -> u16 {
    tab_count.saturating_sub(1) as u16 * TAB_DIVIDER_WIDTH
}

fn tab_width(id: ComponentId, mode: TabNameMode) -> u16 {
    TAB_SUPERSCRIPT_WIDTH + Span::raw(tab_name(id, mode)).width() as u16 + TAB_PADDING_WIDTH
}

fn tab_name(id: ComponentId, mode: TabNameMode) -> std::borrow::Cow<'static, str> {
    let key = match (id, mode) {
        (ComponentId::Overview, TabNameMode::Full) => "tabs.overview",
        (ComponentId::Connections, TabNameMode::Full) => "tabs.connections",
        (ComponentId::Proxies, TabNameMode::Full) => "tabs.proxies",
        (ComponentId::Logs, TabNameMode::Full) => "tabs.logs",
        (ComponentId::Rules, TabNameMode::Full) => "tabs.rules",
        (ComponentId::Config, TabNameMode::Full) => "tabs.config",
        (ComponentId::Overview, TabNameMode::Short) => "tabs.short.overview",
        (ComponentId::Connections, TabNameMode::Short) => "tabs.short.connections",
        (ComponentId::Proxies, TabNameMode::Short) => "tabs.short.proxies",
        (ComponentId::Logs, TabNameMode::Short) => "tabs.short.logs",
        (ComponentId::Rules, TabNameMode::Short) => "tabs.short.rules",
        (ComponentId::Config, TabNameMode::Short) => "tabs.short.config",
        #[cfg(core_manage)]
        (ComponentId::Manage, TabNameMode::Full) => "tabs.manage",
        #[cfg(core_manage)]
        (ComponentId::Manage, TabNameMode::Short) => "tabs.short.manage",
        _ => return std::borrow::Cow::Borrowed(id.full_name()),
    };
    rust_i18n::t!(key)
}

fn tabs_full_width() -> u16 {
    TABS.iter().map(|&id| tab_width(id, TabNameMode::Full)).sum::<u16>() + divider_width(TABS.len())
}

fn tab_short_widths() -> Vec<u16> {
    TABS.iter().map(|&id| tab_width(id, TabNameMode::Short)).collect()
}

fn tabs_short_width() -> u16 {
    tab_short_widths().iter().sum::<u16>() + divider_width(TABS.len())
}

fn visible_tabs(available_width: u16, selected: usize) -> (TabNameMode, Range<usize>) {
    if available_width >= tabs_full_width() {
        return (TabNameMode::Full, 0..TABS.len());
    }
    if available_width >= tabs_short_width() {
        return (TabNameMode::Short, 0..TABS.len());
    }

    (
        TabNameMode::Short,
        visible_tab_range(
            tab_short_widths().as_slice(),
            selected,
            tabs_short_width().saturating_sub(available_width),
        ),
    )
}

fn visible_tab_range(widths: &[u16], selected: usize, mut overflow_width: u16) -> Range<usize> {
    if selected >= widths.len() {
        return 0..0;
    };

    let mut start = 0;
    let mut end = widths.len();

    // The full short tab list is only slightly wider in normal narrow layouts,
    // so trimming from the full range usually takes fewer rounds than expanding
    // from the selected tab.
    while overflow_width > 0 && end - start > 1 {
        let can_trim_left = start < selected;
        let can_trim_right = end > selected + 1;

        let trim_left = match (can_trim_left, can_trim_right) {
            (false, false) => break,
            (true, false) => true,
            (false, true) => false,
            (true, true) => {
                let left_count = selected - start;
                let right_count = end - selected - 1;

                left_count >= right_count
            }
        };

        let trimmed_width = if trim_left {
            start += 1;
            widths[start - 1]
        } else {
            end -= 1;
            widths[end]
        } + TAB_DIVIDER_WIDTH;

        overflow_width = overflow_width.saturating_sub(trimmed_width);
    }

    start..end
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    use super::*;

    #[tokio::test]
    async fn release_checks_run_at_start_periodically_and_on_demand() -> anyhow::Result<()> {
        let rendered = Arc::new(Notify::new());
        let mut ctx = ComponentContext::test_ctx();
        ctx.render = RenderRequester::new(Arc::clone(&rendered));
        let mut header = HeaderComponent::new(&ctx, SharedVersionUpdateState::default());
        // Keep every check on the no-network path inside refresh().
        header.update_state.set_refreshing();

        header.start_release_checker()?;
        let id = header.release_checker.as_ref().unwrap().id();
        tokio::time::timeout(Duration::from_secs(5), rendered.notified())
            .await
            .expect("the first check runs at start");

        // A second start and an on-demand refresh both reuse the running task.
        header.start_release_checker()?;
        assert_eq!(header.release_checker.as_ref().unwrap().id(), id);
        header.update(Action::RefreshVersion)?;
        assert_eq!(header.release_checker.as_ref().unwrap().id(), id);
        tokio::time::timeout(Duration::from_secs(5), rendered.notified())
            .await
            .expect("a requested check runs");
        assert!(!header.release_checker.as_ref().unwrap().is_finished());
        Ok(())
    }

    /// An API whose one `/version` request is answered with `answer`, or hung up on when `None`.
    async fn probing_api(answer: Option<&'static str>) -> anyhow::Result<Api> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            let mut request = Vec::new();
            loop {
                match socket.read_u8().await {
                    Ok(byte) => {
                        request.push(byte);
                        if request.ends_with(b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(_) => return,
                }
            }
            let Some(answer) = answer else { return };
            let _ = socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    )
                    .as_bytes(),
                )
                .await;
        });
        let config = Config {
            mihomo: crate::config::MihomoApiConfig {
                endpoint: format!("http://{address}").parse()?,
                secret: None,
            },
            ..crate::config::default_config()?
        };
        Api::new(&config)
    }

    #[tokio::test]
    async fn views_reload_once_the_core_answers_again() -> anyhow::Result<()> {
        async fn probe(
            version: &Mutex<CoreVersion>,
            answer: Option<&'static str>,
            actions: &mpsc::UnboundedSender<Action>,
            render_requester: &RenderRequester,
        ) -> anyhow::Result<()> {
            let api = probing_api(answer).await?;
            HeaderComponent::probe_version(&api, version, actions, render_requester).await;
            Ok(())
        }

        let (actions, mut events) = mpsc::unbounded_channel();
        let render_requester = ComponentContext::test_ctx().render;
        const V1: &str = r#"{"meta":true,"version":"v1"}"#;
        const V2: &str = r#"{"meta":true,"version":"v2"}"#;

        // The first observation never counts, whether the Core answers or not.
        let version = Mutex::new(CoreVersion::Unknown);
        probe(&version, Some(V1), &actions, &render_requester).await?;
        assert!(
            matches!(&*version.lock().unwrap(), CoreVersion::Known(version) if version.ends_with("v1"))
        );
        assert!(events.try_recv().is_err());
        let version = Mutex::new(CoreVersion::Unknown);
        probe(&version, None, &actions, &render_requester).await?;
        assert_eq!(*version.lock().unwrap(), CoreVersion::Offline);
        assert!(events.try_recv().is_err());

        // Reaching the Core again reloads the other views; the same answer does not.
        probe(&version, Some(V1), &actions, &render_requester).await?;
        assert!(matches!(events.try_recv()?, Action::CoreStateChanged));
        probe(&version, Some(V1), &actions, &render_requester).await?;
        assert!(events.try_recv().is_err());

        // Another version behind the same endpoint changed what the views show as well.
        probe(&version, Some(V2), &actions, &render_requester).await?;
        assert!(matches!(events.try_recv()?, Action::CoreStateChanged));
        Ok(())
    }

    #[test]
    fn an_unreachable_core_is_shown_as_offline_in_red() -> anyhow::Result<()> {
        use anyhow::Context as _;

        let state = SharedVersionUpdateState::default();
        let mut header = HeaderComponent::new(&ComponentContext::test_ctx(), state);
        let mut terminal = Terminal::new(TestBackend::new(120, 1))?;
        // Column of the cell that starts `needle`; cells are compared rather than offsets.
        let column_of = |terminal: &Terminal<TestBackend>, needle: &str| -> Option<u16> {
            let buffer = terminal.backend().buffer();
            let chars: Vec<char> = needle.chars().collect();
            (0..120 - chars.len() as u16).find(|&x| {
                chars.iter().enumerate().all(|(index, expected)| {
                    buffer[(x + index as u16, 0)].symbol() == expected.to_string()
                })
            })
        };

        *header.version.lock().unwrap() = CoreVersion::Known("v1.2.3".into());
        terminal.draw(|frame| header.draw(frame, frame.area()).unwrap())?;
        let column = column_of(&terminal, "v1.2.3").context("known version")?;
        assert_eq!(terminal.backend().buffer()[(column, 0)].fg, Color::Blue);

        *header.version.lock().unwrap() = CoreVersion::Offline;
        terminal.draw(|frame| header.draw(frame, frame.area()).unwrap())?;
        let offline = rust_i18n::t!("status.offline");
        let column = column_of(&terminal, offline.as_ref()).context("offline label")?;
        assert_eq!(terminal.backend().buffer()[(column, 0)].fg, Color::Red);
        Ok(())
    }

    fn width_for(widths: &[u16], range: Range<usize>) -> u16 {
        widths[range.clone()].iter().sum::<u16>() + divider_width(range.len())
    }

    #[test]
    fn visible_tab_range_cases() {
        #[derive(Debug)]
        struct Case {
            widths: Vec<u16>,
            selected: usize,
            overflow_width: u16,
            expected: Range<usize>,
        }

        let cases = [
            Case { widths: vec![3, 3, 3], selected: 1, overflow_width: 0, expected: 0..3 },
            Case { widths: vec![7, 7, 7], selected: 1, overflow_width: 100, expected: 1..2 },
            Case { widths: vec![5; 8], selected: 5, overflow_width: 30, expected: 4..7 },
            Case { widths: vec![5; 8], selected: 6, overflow_width: 30, expected: 5..8 },
        ];

        for case in cases {
            assert_eq!(
                visible_tab_range(&case.widths, case.selected, case.overflow_width),
                case.expected,
                "{case:?}"
            );
        }
    }

    #[test]
    fn visible_tabs_mode_cases() {
        let cases = [
            (tabs_full_width(), TabNameMode::Full, 0..TABS.len()),
            (tabs_short_width(), TabNameMode::Short, 0..TABS.len()),
        ];

        for (available_width, expected_mode, expected_range) in cases {
            let (mode, range) = visible_tabs(available_width, 0);

            assert_eq!(mode, expected_mode);
            assert_eq!(range, expected_range);
        }
    }

    #[test]
    fn visible_tabs_clips_short_tabs_when_short_width_does_not_fit() {
        let selected = TABS.len() - 1;
        let (mode, range) = visible_tabs(tabs_short_width() - 1, selected);

        assert_eq!(mode, TabNameMode::Short);
        assert!(range.contains(&selected));
        assert!(range.end < TABS.len() || range.start > 0);
        assert!(width_for(tab_short_widths().as_slice(), range) < tabs_short_width());
    }
}
