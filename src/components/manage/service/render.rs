use ratatui::style::Stylize;
use ratatui::symbols::line::HORIZONTAL;
use ratatui::text::{Line, Span};
use rust_i18n::t;

use super::ServiceComponent;
use crate::components::manage::notice_line;
use crate::config::ManageConfig;
use crate::mihomo::{CoreStatus, MihomoPaths};
use crate::store::manage::applied::AppliedState;
use crate::ui::layout::abbreviate_home;
use crate::utils::time::format_timestamp_from_now;

impl ServiceComponent {
    pub(super) fn details(&self) -> Vec<Line<'_>> {
        let (mode, paths) = match &self.manage {
            None => return self.disabled_details(),
            Some(ManageConfig::Direct(config)) => (t!("service.direct_process"), &config.paths),
            Some(ManageConfig::Service(config)) => (t!("service.system_service"), &config.paths),
        };
        let mut lines = vec![
            detail_line(t!("service.mode"), mode),
            detail_line(t!("service.status"), self.status_line()),
            detail_line(t!("service.profile.label"), self.applied_line()),
            Line::default(),
        ];
        let notices = self.notices();
        if !notices.is_empty() {
            lines.extend(notices);
            lines.push(Line::default());
        }
        lines.push(Line::raw("Mihomo").cyan().bold());
        push_paths(&mut lines, paths, None);
        if let Some(files) = &self.direct_files {
            lines.push(Line::default());
            lines.push(Line::raw("Mihomo TUI").cyan().bold());
            for (key, value) in files {
                lines.push(detail_line(t!(*key), value.as_str()));
            }
        }
        self.push_service_details(&mut lines);
        lines
    }

    fn disabled_details(&self) -> Vec<Line<'_>> {
        vec![
            Line::raw(t!("service.disabled")),
            Line::default(),
            detail_line(t!("ui.tui_config"), abbreviate_home(&self.tui_config_path)),
            Line::default(),
            Line::raw(t!("service.enable_hint")),
            Line::default(),
            detail_line("direct", t!("service.direct_hint")),
            detail_line("service", t!("service.system_hint")),
        ]
    }

    fn push_service_details<'a>(&'a self, lines: &mut Vec<Line<'a>>) {
        let Some(ManageConfig::Service(config)) = &self.manage else { return };
        lines.push(Line::default());
        lines.push(Line::raw("systemd").cyan().bold());
        lines.push(detail_line(t!("service.unit_name"), config.unit_name.as_ref()));
        if let Some(service) = &self.service_status {
            if let Some(unit) = &service.unit_path {
                lines.push(detail_line(t!("service.unit_file"), abbreviate_home(unit)));
            }
            if let Some(enabled) = service.starts_at_boot {
                let value = if enabled { t!("ui.yes") } else { t!("ui.no") };
                lines.push(detail_line(t!("service.starts_at_boot"), value));
            }
            if service.installed {
                let owner = if service.managed {
                    Span::raw(env!("CARGO_PKG_NAME"))
                } else {
                    Span::raw(t!("service.unconfirmed_owner")).yellow()
                };
                lines.push(detail_line(t!("service.managed_by"), owner));
            }
        }
    }

    fn status_line(&self) -> Line<'static> {
        let status = match &self.status {
            None => vec![Span::raw(HORIZONTAL).dark_gray()],
            Some(Ok(CoreStatus::Stopped))
                if self.service_status.as_ref().is_some_and(|unit| !unit.installed) =>
            {
                vec![Span::raw(t!("service.not_installed")).yellow()]
            }
            Some(Ok(CoreStatus::Stopped)) => vec![Span::raw(t!("service.stopped"))],
            Some(Ok(CoreStatus::Running(pid))) => {
                vec![Span::raw(t!("service.running")).green(), Span::raw(format!(" (PID {pid})"))]
            }
            Some(Ok(CoreStatus::Unmanaged(pid))) => {
                vec![Span::raw(t!("service.unconfirmed_mihomo", pid = pid)).yellow()]
            }
            Some(Err(error)) => vec![Span::raw(format!("{error:#}")).yellow()],
        };
        Line::from(status)
    }

    /// The `Profile` row: which Profile wrote the configuration file, and what became of it.
    pub(super) fn applied_line(&self) -> Line<'static> {
        match &self.applied {
            // `detail_line` keeps only the spans, so the color belongs on them.
            AppliedState::None => Line::from(vec![t!("service.profile.none").dark_gray()]),
            AppliedState::Applied { record, candidate_changed } => {
                let mut line = Line::from(vec![record.name.clone().green()]);
                if !record.reloaded {
                    line.push_span(format!(" · {}", t!("service.profile.not_reloaded")).yellow());
                }
                if *candidate_changed {
                    line.push_span(
                        format!(" · {}", t!("service.profile.candidate_changed")).yellow(),
                    );
                }
                let applied = t!(
                    "service.profile.applied_at",
                    time = format_timestamp_from_now(record.applied_at)
                );
                line.push_span(format!(" · {applied}").dark_gray());
                line
            }
            AppliedState::FileChanged(record) => Line::from(vec![
                t!("service.profile.file_changed", name = record.name.as_str()).yellow(),
            ]),
            AppliedState::FileMissing(record) => Line::from(vec![
                t!("service.profile.file_missing", name = record.name.as_str()).yellow(),
            ]),
            AppliedState::FileUnreadable(record) => Line::from(vec![
                t!("service.profile.file_unreadable", name = record.name.as_str()).yellow(),
            ]),
            AppliedState::ProfileRemoved(record) => Line::from(vec![
                t!("service.profile.removed", name = record.name.as_str()).yellow(),
            ]),
        }
    }

    pub(super) fn notices(&self) -> Vec<Line<'_>> {
        let mut lines = Vec::new();
        if let Some(error) = &self.operation_error {
            lines.push(notice_line(error.as_str()));
        }
        let Some(service) = &self.service_status else { return lines };
        let command = concat!(env!("CARGO_PKG_NAME"), " core install");
        if !service.installed {
            lines.push(notice_line(t!("service.install_hint", command = command)));
            return lines;
        }
        if service.loaded == Some(false) {
            lines.push(notice_line(t!("service.not_loaded")));
        }
        if let Some(warning) = service.paths_warning() {
            let message = t!(warning.message_key(), command = command);
            lines.push(notice_line(message));
            if let (Some(paths), Some(matches)) = (&service.paths, service.path_matches) {
                push_paths(&mut lines, paths, Some(matches));
            }
        }
        lines
    }
}

fn push_paths<'a>(
    lines: &mut Vec<Line<'a>>,
    paths: &'a MihomoPaths,
    matches: Option<crate::mihomo::PathMatches>,
) {
    let labels = match matches {
        None => [
            Some(t!("service.executable")),
            Some(t!("service.data_directory")),
            Some(t!("ui.configuration")),
        ],
        Some(m) => [
            (!m.core).then(|| t!("service.unit_core")),
            (!m.data).then(|| t!("service.unit_data")),
            (!m.config).then(|| t!("service.unit_config")),
        ],
    };
    let values = [&paths.core_path, &paths.data_dir, &paths.config_path];
    for (label, path) in labels.into_iter().zip(values) {
        if let Some(label) = label {
            lines.push(detail_line(label, abbreviate_home(path)));
        }
    }
}

fn detail_line<'a>(label: impl Into<Span<'a>>, value: impl Into<Line<'a>>) -> Line<'a> {
    let label = label.into();
    let padding = " ".repeat(16usize.saturating_sub(label.width()) + 2);
    let mut spans = vec![label.dark_gray(), Span::raw(padding)];
    spans.extend(value.into().spans);
    Line::from(spans)
}
