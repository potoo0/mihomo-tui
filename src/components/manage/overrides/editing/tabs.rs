use std::path::Path;

use anyhow::Result;
use crossterm::event::KeyEvent;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Span;
use strum::VariantArray;

use super::fields::FieldsTab;
use super::lists::ListTab;
use super::yaml::YamlTab;
use crate::app::action::Action;
use crate::store::manage::overrides::OverrideMetadata;
use crate::ui::shortcut::Shortcut;

#[derive(Clone, Copy, Default, PartialEq, Eq, VariantArray)]
pub(super) enum EditorTab {
    #[default]
    Fields,
    Rules,
    Proxies,
    ProxyGroups,
    Yaml,
}

impl EditorTab {
    pub(super) const COUNT: usize = Self::VARIANTS.len();

    pub(super) fn index(self) -> usize {
        self as usize
    }

    pub(super) fn step(self, delta: isize) -> Self {
        let count = Self::COUNT as isize;
        let index = (self as isize + delta.rem_euclid(count)) % count;
        Self::VARIANTS[index as usize]
    }

    pub(super) fn title_key(self) -> &'static str {
        match self {
            Self::Fields => "overrides.editor.fields",
            Self::Rules => "tabs.rules",
            Self::Proxies => "tabs.proxies",
            Self::ProxyGroups => "overrides.editor.groups",
            Self::Yaml => "overrides.editor.yaml",
        }
    }
}

pub(super) fn push_tab_title(
    spans: &mut Vec<Span<'static>>,
    title: impl Into<Span<'static>>,
    selected: bool,
) {
    if !spans.is_empty() {
        spans.push(Span::raw(" │ "));
    }
    let title: Span<'static> = title.into();
    if selected {
        spans.extend(["[".cyan().bold(), title.cyan().bold(), "]".cyan().bold()]);
    } else {
        spans.push(title.dark_gray());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ValidationOutcome {
    Valid,
    Invalid,
}

pub(super) struct TabContext<'a> {
    pub(super) metadata: &'a mut OverrideMetadata,
    error: &'a mut Option<String>,
}

impl<'a> TabContext<'a> {
    pub(super) fn new(metadata: &'a mut OverrideMetadata, error: &'a mut Option<String>) -> Self {
        Self { metadata, error }
    }

    pub(super) fn clear_error(&mut self) {
        *self.error = None;
    }
}

pub(super) enum TabKeyOutcome {
    Ignored,
    Consumed,
    Action(Action),
}

pub(super) trait TabContent {
    fn shortcuts(&self) -> Vec<Shortcut>;
    fn activate(&mut self, _metadata: &OverrideMetadata) {}
    fn reload(&mut self, _metadata: &OverrideMetadata) {}

    fn validate(&mut self, _metadata: &OverrideMetadata) -> ValidationOutcome {
        ValidationOutcome::Valid
    }

    fn handle_key(&mut self, context: TabContext<'_>, event: KeyEvent) -> Result<TabKeyOutcome>;
    fn finish_external_editor(
        &mut self,
        _filepath: &Path,
        _context: TabContext<'_>,
    ) -> Result<bool> {
        Ok(false)
    }
    fn draw(&mut self, frame: &mut Frame, area: Rect, metadata: &OverrideMetadata);
}

pub(super) fn create_tabs(name: &str, focus_name: bool) -> [Box<dyn TabContent>; EditorTab::COUNT] {
    std::array::from_fn(|index| -> Box<dyn TabContent> {
        match EditorTab::VARIANTS[index] {
            EditorTab::Fields => Box::new(FieldsTab::new(name, focus_name)),
            EditorTab::Rules => Box::new(ListTab::rules()),
            EditorTab::Proxies => Box::new(ListTab::proxies()),
            EditorTab::ProxyGroups => Box::new(ListTab::proxy_groups()),
            EditorTab::Yaml => Box::new(YamlTab::default()),
        }
    })
}
