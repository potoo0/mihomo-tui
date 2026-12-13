mod service;
mod trust;

#[cfg(test)]
use std::path::Path;

use anyhow::Result;
use const_format::concatcp;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use strum::VariantArray;

use self::service::ServiceComponent;
use crate::app::action::Action;
use crate::components::sub_tab::{SubTab, SubTabHost};
use crate::components::{
    Component, ComponentContext, ComponentId, ComponentIdentity, SubTabComponent,
};
use crate::mihomo::DirectPaths;
use crate::store::hub::StoreLifecycle;
use crate::ui::layout::abbreviate_home;
use crate::ui::shortcut::Shortcut;
use crate::ui::symbols;

const WARNING_PREFIX: &str = concatcp!(symbols::WARNING, " ");

#[derive(Clone, Copy, Default, PartialEq, Eq, VariantArray)]
enum ManageSubTab {
    #[default]
    Service,
}

impl StoreLifecycle for ManageSubTab {}

impl SubTab for ManageSubTab {
    fn index(self) -> usize {
        self as usize
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::Service => "tabs.service",
        }
    }

    fn create(self, ctx: &ComponentContext) -> Result<Box<dyn SubTabComponent>> {
        let component: Box<dyn SubTabComponent> = match self {
            Self::Service => Box::new(ServiceComponent::new(ctx)),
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
