#[cfg(core_manage)]
mod manage;

use std::path::PathBuf;
use std::sync::Arc;

#[cfg(core_manage)]
pub use manage::{CoreOperation, ManageAction, OperationResult};

use crate::app::message::{AppMessage, MsgBoxRequest};
use crate::components::{ComponentId, FocusTarget};
use crate::models::proxy::Proxy;
use crate::models::{Connection, Version};
use crate::ui::shortcut::Shortcut;
use crate::utils::editor::Editor;

#[derive(Debug, Clone)]
pub enum Action {
    Tick,
    LanguageSelect,
    LanguageChanged(crate::i18n::Language),
    Resize(u16, u16),
    Quit,
    Focus(FocusTarget),
    /// Explicitly end interaction with the target.
    ///
    /// - `Filter`: leave input mode and retain the component.
    /// - `Popup(id)`: **close the popup and destroy its component**, then restore focus to the
    ///   underlying layer. Other popup instances remain alive.
    ///
    /// This is a command, not a notification that focus moved elsewhere.
    /// Opening a child popup must only send `Focus(child)`, never `Unfocus(parent)`.
    Unfocus(FocusTarget),
    Info(AppMessage),
    Error(AppMessage),
    /// Show a message-box popup; replaces any message box already on display.
    MsgBox(MsgBoxRequest),
    AppUpdateRequest,
    SelfUpdate(bool),
    RefreshVersion,
    CoreVersionUpdated(Version),
    /// The Core started, restarted, or reloaded its configuration; drop cached API data.
    CoreStateChanged,
    SpawnExternalEditor {
        editor: Editor,
        filepath: PathBuf,
    },
    Help,
    TabSwitch(ComponentId),
    Shortcuts(Vec<Shortcut>),
    /// Rebuild the footer shortcuts from the active page or topmost popup.
    RefreshShortcuts,
    ConnectionDetail(Arc<Connection>),
    ConnectionsSetting(Vec<String>),
    ConnectionsSettingChanged,
    /// Runtime settings changed; schedule persistence without refreshing data.
    RuntimeConfigChanged,
    /// Sent when the filter pattern is changed via user input.
    FilterChanged(Option<String>),
    /// Programmatically sets the filter placeholder field list for the current tab.
    FilterPlaceholder(Option<Vec<&'static str>>),
    /// Programmatically sets the filter pattern without re-triggering `FilterChanged`.
    FilterSet(Option<String>),
    ConnectionTerminateRequest(Arc<Connection>),
    ConnectionBatchTerminateRequest(Vec<String>),
    ProxyDetail(String),
    ProxyInspect(Arc<Proxy>),
    ProxySetting,
    ProxySettingChanged,
    ProxyProviderDetail(String),
    DnsQuery,
    DnsQueryResultReady,
    #[cfg(core_manage)]
    Manage(ManageAction),
}

impl Action {
    /// Whether handlers for this action must run even for idle tabs.
    ///
    /// - `Quit` is a shutdown signal for the component's lifetime, so idle tabs must still finalize
    ///   pending work before the app exits.
    /// - `LanguageChanged` updates locale-dependent state used by cached filter views, so idle tabs
    ///   must recompute those views.
    /// - `CoreStateChanged` invalidates every cached view of the Core, idle or not.
    pub fn broadcasts_to_idle(&self) -> bool {
        matches!(self, Self::Quit | Self::LanguageChanged(_) | Self::CoreStateChanged)
    }
}
