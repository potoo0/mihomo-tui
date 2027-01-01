mod applied;
mod delete;
mod overrides;
mod popup;
mod profile;
mod service;
mod trust;

use std::path::Path;

use anyhow::Result;
use const_format::concatcp;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use rust_i18n::t;
use strum::VariantArray;

use self::overrides::OverrideComponent;
pub use self::popup::ManagePopupId;
use self::profile::ProfileComponent;
use self::service::ServiceComponent;
use crate::app::action::Action;
use crate::components::sub_tab::{SubTab, SubTabHost};
use crate::components::{
    Component, ComponentContext, ComponentId, ComponentIdentity, SubTabComponent,
};
use crate::mihomo::DirectPaths;
use crate::store::hub::StoreLifecycle;
use crate::ui::layout::{abbreviate_home, ellipsize_start};
use crate::ui::shortcut::Shortcut;
use crate::ui::symbols;

const WARNING_PREFIX: &str = concatcp!(symbols::WARNING, " ");

enum Selection<'a> {
    First,
    Keep,
    ById(&'a str),
}

impl Selection<'_> {
    fn restore<'a>(
        self,
        focused: &mut Option<usize>,
        mut ids: impl ExactSizeIterator<Item = &'a str>,
    ) {
        let previous = focused.unwrap_or(0);
        let last = ids.len().saturating_sub(1);
        let index = match self {
            Self::First => 0,
            Self::Keep => previous,
            Self::ById(id) => ids.position(|entry| entry == id).unwrap_or(previous),
        };
        *focused = Some(index.min(last));
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, VariantArray)]
enum ManageSubTab {
    #[default]
    Service,
    Profile,
    Overrides,
}

impl ManageSubTab {
    fn scan_warning(self, errors: &[anyhow::Error]) -> Option<String> {
        let error = errors.first()?;
        let item = t!(self.title_key());
        Some(
            t!("ui.scan_warning", item = item, count = errors.len(), error = format!("{error:#}"))
                .into_owned(),
        )
    }

    fn scan_failed(self, error: &anyhow::Error) -> String {
        let item = t!(self.title_key());
        t!("ui.scan_failed", item = item, error = format!("{error:#}")).into_owned()
    }
}

impl StoreLifecycle for ManageSubTab {}

impl SubTab for ManageSubTab {
    fn index(self) -> usize {
        self as usize
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::Service => "tabs.service",
            Self::Profile => "tabs.profiles",
            Self::Overrides => "ui.overrides",
        }
    }

    fn create(self, ctx: &ComponentContext) -> Result<Box<dyn SubTabComponent>> {
        let component: Box<dyn SubTabComponent> = match self {
            Self::Service => Box::new(ServiceComponent::new(ctx)),
            Self::Profile => Box::new(ProfileComponent::new(ctx)),
            Self::Overrides => Box::new(OverrideComponent::new(ctx)),
        };
        Ok(component)
    }
}

pub struct ManageComponent {
    host: SubTabHost<ManageSubTab>,
}

impl ManageComponent {
    pub fn new(ctx: &ComponentContext) -> Result<Self> {
        Ok(Self { host: SubTabHost::new(ctx)? })
    }
}

impl ComponentIdentity for ManageComponent {
    fn id(&self) -> ComponentId {
        ComponentId::Manage
    }
}

impl Component for ManageComponent {
    fn start(&mut self) -> Result<()> {
        self.host.start()
    }

    fn shortcuts(&self) -> Vec<Shortcut> {
        self.host.shortcuts()
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        self.host.handle_key_event(key)
    }

    fn handle_mouse_event(&mut self, mouse: MouseEvent) -> Result<Option<Action>> {
        self.host.handle_mouse_event(mouse)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::TabSwitch(tab) if tab == self.id() => self.host.activate_selected(),
            Action::TabSwitch(_) => Ok(None),
            _ => self.host.update(action),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        self.host.draw(frame, area)
    }
}

fn notice_line<'a>(message: impl Into<Span<'a>>) -> Line<'a> {
    Line::from(vec![Span::raw(WARNING_PREFIX), message.into()]).yellow()
}

fn draw_scan_warning(frame: &mut Frame, area: Rect, warning: Option<&str>) -> Rect {
    let Some(warning) = warning else { return area };
    let [body, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).areas(area);
    let lines = warning.lines().map(notice_line).collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), footer);
    body
}

/// A dark-gray `label: ` pair shared by the detail panes.
pub(super) fn field_label(key: &'static str) -> [Span<'static>; 2] {
    [t!(key).dark_gray(), ": ".dark_gray()]
}

fn path_line(key: &'static str, path: &Path, width: u16) -> Line<'static> {
    let [label, separator] = field_label(key);
    let mut line = Line::from(vec![label, separator]);
    let width = usize::from(width).saturating_sub(line.width());
    let path = abbreviate_home(path);
    line.push_span(ellipsize_start(&path, width).into_owned());
    line
}

pub(super) fn direct_storage_files(paths: &DirectPaths) -> [(&'static str, String); 2] {
    [
        (
            "service.runtime_files",
            format!("{}/{{lock,process.json}}", abbreviate_home(&paths.runtime_dir)),
        ),
        (
            "service.persistent_files",
            format!("{}/{{trusted.json,mihomo*.log}}", abbreviate_home(&paths.data_dir)),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_keeps_the_tail_within_the_available_columns() {
        let path = Path::new("overrides/测试.yaml");
        assert_eq!(path_line("ui.path", path, 16).to_string(), "Path: …测试.yaml");
        assert_eq!(path_line("ui.path", path, 15).to_string(), "Path: …试.yaml");
        assert_eq!(path_line("ui.path", path, 6).to_string(), "Path: ");
    }

    #[test]
    fn direct_storage_files_abbreviate_both_directories() {
        let Some(home) = std::env::home_dir() else { return };
        let paths = DirectPaths::new(home.join("run"), home.join("data"));
        let [(_, runtime), (_, persistent)] = direct_storage_files(&paths);
        assert_eq!(
            runtime,
            format!("{}/{{lock,process.json}}", Path::new("~").join("run").display())
        );
        assert_eq!(
            persistent,
            format!("{}/{{trusted.json,mihomo*.log}}", Path::new("~").join("data").display())
        );
    }
}
