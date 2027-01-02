use std::borrow::Cow;
use std::path::absolute;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Margin, Rect};
use ratatui::prelude::{Color, Style};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

use crate::app::action::Action;
use crate::components::{Component, ComponentContext, HORIZ_STEP, PopupComponent, PopupId};
use crate::config::runtime::runtime_path_for;
#[cfg(core_manage)]
use crate::config::{ManageConfig, get_project_dir};
#[cfg(core_manage)]
use crate::mihomo::DirectPaths;
use crate::ui::layout::{abbreviate_home, popup_area, top_title_line};
use crate::ui::scrollbar::Scroller;
use crate::ui::shortcut::{DEFAULT_HL_COLOR, Fragment, Shortcut};
use crate::ui::symbols::arrow;

const REPOSITORY_URL: &str =
    concat!(env!("CARGO_PKG_REPOSITORY"), "/tree/v", env!("CARGO_PKG_VERSION"));
const HELP_GAP: u16 = 4;

#[derive(Debug)]
pub struct HelpComponent {
    files: Vec<(Line<'static>, String)>,
    scroller: Scroller,
    horiz_scroller: Scroller,
}

enum HelpRow<'a> {
    Empty,
    Title(Line<'a>),
    Entry { left: Line<'a>, right: Span<'a> },
}

impl<'a> HelpRow<'a> {
    fn key_title(s: impl Into<Span<'static>>) -> Self {
        let s = s.into();
        Self::Title(Line::from(vec![
            "--- ".into(),
            localized_span(&s).italic().bold(),
            " ---".into(),
        ]))
    }

    fn entry(left: impl Into<Span<'static>>, right: impl Into<Span<'static>>) -> Self {
        let left = left.into();
        let right = right.into();
        Self::Entry { left: Line::from(vec![localized_span(&left)]), right: localized_span(&right) }
    }

    fn key_entry(key: &'static str, description: &'static str) -> Self {
        Self::entry(Span::styled(key, Style::default().fg(DEFAULT_HL_COLOR)), description)
    }

    fn file(label: &Line<'static>, path: &'a str) -> Self {
        let left = Line::from(
            label.spans.iter().map(|span| localized_span(span).bold()).collect::<Vec<_>>(),
        );
        Self::Entry { left, right: Span::raw(path) }
    }
}

fn localized_span(span: &Span<'static>) -> Span<'static> {
    let content = match &span.content {
        Cow::Borrowed(key) => rust_i18n::t!(*key),
        Cow::Owned(key) => Cow::Owned(rust_i18n::t!(key.as_str()).into_owned()),
    };
    Span::styled(content, span.style)
}

impl HelpComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        Self {
            files: build_files(ctx),
            scroller: Default::default(),
            horiz_scroller: Scroller::new(HORIZ_STEP),
        }
    }

    fn rows<'a>(files: &'a [(Line<'static>, String)]) -> Vec<HelpRow<'a>> {
        let mut rows = vec![
            HelpRow::Empty,
            HelpRow::entry(Span::raw("help.version").bold(), REPOSITORY_URL),
            HelpRow::Empty,
            HelpRow::key_title("help.section.files"),
        ];
        rows.extend(files.iter().map(|(label, path)| HelpRow::file(label, path)));
        rows.extend([
            // >>> key bindings
            HelpRow::Empty,
            HelpRow::entry(Span::raw("help.key").bold(), Span::raw("help.description").bold()),
            // common key bindings
            HelpRow::key_title("help.section.common"),
            HelpRow::key_entry("?", "help.common.open_help"),
            HelpRow::key_entry("q", "help.common.quit_or_close_help"),
            HelpRow::key_entry("Ctrl+c", "help.common.quit_program"),
            HelpRow::key_entry("Number", "help.common.switch_tab"),
            HelpRow::key_entry("[ / Ctrl+Shift+Tab", "help.common.previous_tab"),
            HelpRow::key_entry("] / Ctrl+Tab", "help.common.next_tab"),
            HelpRow::key_entry("Tab / Shift+Tab", "help.common.switch_subtab"),
            HelpRow::key_entry("k / Up, j / Down", "help.common.vertical_navigation"),
            HelpRow::key_entry("h / Left, l / Right", "help.common.horizontal_navigation"),
            HelpRow::key_entry("g, G", "help.common.first_or_last"),
            HelpRow::key_entry("PageUp, Space / PageDown", "help.common.page_navigation"),
            HelpRow::key_entry("Esc", "help.common.cancel_back_or_live"),
            HelpRow::key_entry("Enter", "help.common.confirm_or_detail"),
            HelpRow::key_entry("Ctrl+l", "help.common.clear_idle_tabs"),
            HelpRow::key_entry("Ctrl+u", "help.common.open_updates"),
            HelpRow::key_entry("L", "help.common.open_language"),
            // filter / proxy setting input keys
            HelpRow::Empty,
            HelpRow::key_title("help.section.input_box"),
            HelpRow::key_entry("Shift+Tab, Tab", "help.input.navigate_fields"),
            HelpRow::key_entry("Left, Right, Ctrl+Left, Ctrl+Right", "help.input.move_cursor"),
            HelpRow::key_entry("Back, Ctrl+Back, Del, Ctrl-Del", "help.input.delete"),
            HelpRow::key_entry("Ctrl+y", "help.input.yank_deleted_word"),
            HelpRow::key_entry("Home, End", "help.input.line_edges"),
            // filter syntax
            HelpRow::Empty,
            HelpRow::key_title("help.section.filter_syntax"),
            HelpRow::entry("str", "help.filter.fuzzy"),
            HelpRow::entry("^str", "help.filter.starts_with"),
            HelpRow::entry("str$", "help.filter.ends_with"),
            HelpRow::entry("^str$", "help.filter.exact"),
            HelpRow::entry("'str", "help.filter.contains"),
            HelpRow::entry("!<pattern>", "help.filter.negate"),
            HelpRow::entry("\"com:443\"", "help.filter.quote_pattern"),
            HelpRow::entry("field:pattern", "help.filter.named_column"),
            HelpRow::entry("field:\"two words\"", "help.filter.quote_value"),
            HelpRow::entry("field1:pat1 field2:pat2 pat3", "help.filter.combine_fields"),
            // `connections` key bindings
            HelpRow::Empty,
            HelpRow::key_title("help.section.connections"),
            HelpRow::key_entry("Left, Right", "help.connections.sort_column"),
            HelpRow::key_entry("t", "help.connections.terminate_selected"),
            HelpRow::key_entry("T", "help.connections.terminate_filtered"),
            HelpRow::key_entry("r", "help.connections.reverse_sort"),
            HelpRow::key_entry("c", "help.connections.capture"),
            HelpRow::key_entry("s", "help.connections.open_settings"),
            HelpRow::key_entry("-, +", "help.connections.resize_sort_column"),
            HelpRow::key_entry("Delete", "help.connections.reset_sort_width"),
            // connections settings
            HelpRow::Empty,
            HelpRow::key_title("help.section.connection_settings"),
            HelpRow::key_entry("Shift+Tab, Tab", "help.connection_settings.navigate_panes"),
            HelpRow::key_entry("Enter", "help.connection_settings.apply"),
            HelpRow::key_entry("Esc", "help.connection_settings.cancel"),
            HelpRow::key_entry("Left, Right", "help.connection_settings.navigate_columns"),
            HelpRow::key_entry("Ctrl+Left, Ctrl+Right", "help.connection_settings.move_column"),
            HelpRow::key_entry("Space", "help.connection_settings.toggle_column"),
            HelpRow::key_entry("a", "help.connection_settings.select_all_columns"),
            HelpRow::key_entry("i", "help.connection_settings.invert_columns"),
            HelpRow::key_entry("Up, Down", "help.connection_settings.navigate_aliases"),
            // proxies / proxy detail
            HelpRow::Empty,
            HelpRow::key_title("help.section.proxies"),
            HelpRow::key_entry("r", "help.proxies.refresh"),
            HelpRow::key_entry("s", "help.proxies.open_settings"),
            HelpRow::key_entry("t", "help.proxies.test"),
            HelpRow::key_entry("i", "help.proxies.inspect"),
            // proxy detail
            HelpRow::Empty,
            HelpRow::key_title("help.section.proxy_detail"),
            HelpRow::key_entry("Enter", "help.proxy_detail.select"),
            HelpRow::key_entry("-, +", "help.proxy_detail.resize_card"),
            HelpRow::key_entry("c", "help.proxy_detail.jump_to_current"),
            HelpRow::key_entry("[, ]", "help.proxy_detail.navigate_groups"),
            HelpRow::key_entry("i", "help.proxies.inspect"),
            HelpRow::key_entry("s", "help.proxy_detail.change_sort"),
            HelpRow::key_entry("S", "help.proxy_detail.reverse_sort"),
            // proxy providers / proxy provider detail
            HelpRow::Empty,
            HelpRow::key_title("help.section.proxy_providers"),
            HelpRow::key_entry("Enter", "help.proxy_providers.show_detail"),
            HelpRow::key_entry("i", "help.proxies.inspect"),
            HelpRow::key_entry("u", "help.proxy_providers.update"),
            // `logs` key bindings
            HelpRow::Empty,
            HelpRow::key_title("help.section.logs"),
            HelpRow::key_entry("e, w, i, d", "help.logs.filter_level"),
            // `rules` key bindings
            HelpRow::Empty,
            HelpRow::key_title("help.section.rules"),
            HelpRow::key_entry("r", "help.rules.refresh"),
            HelpRow::key_entry("t", "help.rules.toggle_disabled"),
            HelpRow::key_entry("s", "help.rules.submit_disabled"),
            // `rule providers` key bindings
            HelpRow::Empty,
            HelpRow::key_title("help.section.rule_providers"),
            HelpRow::key_entry("r", "help.rule_providers.refresh"),
            HelpRow::key_entry("u", "help.rule_providers.update"),
            // `config` key bindings
            HelpRow::Empty,
            HelpRow::key_title("help.section.config"),
            HelpRow::key_entry("Shift+Tab, Tab", "help.config.switch_focus"),
            HelpRow::key_entry("Enter", "help.config.execute"),
            HelpRow::key_entry("e", "help.config.open_external_editor"),
            HelpRow::key_entry("d", "help.config.discard_changes"),
            HelpRow::key_entry("n", "help.config.open_dns_query"),
            // dns query dialog
            HelpRow::Empty,
            HelpRow::key_title("help.section.dns_query"),
            HelpRow::key_entry("Shift+Tab, Tab", "help.dns.navigate_fields"),
            HelpRow::key_entry("Enter", "help.dns.query_records"),
            HelpRow::key_entry("Left, Right", "help.dns.select_type"),
            HelpRow::key_entry("k / Up, j / Down", "help.dns.scroll_answers"),
        ]);
        #[cfg(core_manage)]
        rows.extend([
            HelpRow::Empty,
            HelpRow::key_title("help.section.manage"),
            HelpRow::entry("manage", "help.manage.requirement"),
            HelpRow::Empty,
            HelpRow::key_title("help.section.service"),
            HelpRow::key_entry("s", "help.service.start"),
            HelpRow::key_entry("r", "help.service.restart"),
            HelpRow::key_entry("x", "help.service.stop"),
            HelpRow::Empty,
            HelpRow::key_title("help.section.profiles"),
            HelpRow::key_entry("a, e, d", "help.profiles.edit"),
            HelpRow::key_entry("u", "help.profiles.update"),
            HelpRow::key_entry("o", "help.profiles.bindings"),
            HelpRow::key_entry("v", "help.profiles.preview"),
            HelpRow::key_entry("Enter", "help.profiles.apply"),
            HelpRow::Empty,
            HelpRow::key_title("help.section.override_bindings"),
            HelpRow::key_entry("Space", "help.override_bindings.toggle"),
            HelpRow::key_entry("Ctrl+Up, Ctrl+Down", "help.override_bindings.reorder"),
            HelpRow::key_entry("v", "help.override_bindings.view"),
            HelpRow::key_entry("Enter", "help.override_bindings.save"),
            HelpRow::Empty,
            HelpRow::key_title("help.section.overrides"),
            HelpRow::key_entry("a, e, d", "help.overrides.edit"),
            HelpRow::Empty,
            HelpRow::key_title("help.section.override_editor"),
            HelpRow::key_entry("Shift+Tab, Tab", "help.common.switch_subtab"),
            HelpRow::key_entry("Left, Right", "help.override_editor.switch_list"),
            HelpRow::key_entry("Ctrl+Up, Ctrl+Down", "help.override_editor.reorder"),
            HelpRow::key_entry("e", "help.override_editor.edit_yaml"),
            HelpRow::key_entry("r", "help.override_editor.revert"),
            HelpRow::key_entry("Enter", "help.override_editor.save"),
        ]);
        rows.extend([HelpRow::Empty, HelpRow::Empty]);
        rows
    }

    fn lines<'a>(files: &'a [(Line<'static>, String)], gap: u16, center: u16) -> Vec<Line<'a>> {
        Self::rows(files)
            .into_iter()
            .map(|row| match row {
                HelpRow::Empty => Line::raw(""),
                HelpRow::Title(title) => {
                    let title_len = title.width() as u16;
                    // Center title around our weighted axis (center)
                    let pad_left = center.saturating_sub(title_len / 2);
                    let mut spans = vec![" ".repeat(pad_left as usize).into()];
                    spans.extend(title.spans);
                    Line::from(spans)
                }
                HelpRow::Entry { left, right } => {
                    let left_len = left.width() as u16;

                    // Pad left to align right-edge to center
                    let pad_left = center.saturating_sub(left_len).saturating_sub(gap / 2);
                    let mut spans = vec![" ".repeat(pad_left as usize).into()];
                    spans.extend(left.spans);
                    spans.push(" ".repeat(gap as usize).into());
                    spans.push(right);
                    Line::from(spans)
                }
            })
            .collect()
    }
}

impl PopupComponent for HelpComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::Help
    }
}

impl Component for HelpComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        vec![
            Shortcut::new(vec![
                Fragment::key("?"),
                Fragment::sep("/"),
                Fragment::key("q"),
                Fragment::sep("/"),
                Fragment::key("Esc"),
            ]),
            Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::sep("/"),
                Fragment::key(arrow::UP),
                Fragment::sep("/"),
                Fragment::key("PgUp"),
                Fragment::sep("/"),
                Fragment::key("g"),
                Fragment::label("shortcuts.nav"),
                Fragment::key("G"),
                Fragment::sep("/"),
                Fragment::key("PgDn"),
                Fragment::sep("/"),
                Fragment::key(arrow::DOWN),
                Fragment::sep("/"),
                Fragment::key(arrow::RIGHT),
            ]),
        ]
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        if self.scroller.handle_key_event(key).is_consumed() {
            return Ok(None);
        }
        match key.code {
            KeyCode::Left => self.horiz_scroller.prev(),
            KeyCode::Right => self.horiz_scroller.next(),
            KeyCode::Home => self.horiz_scroller.first(),
            KeyCode::End => self.horiz_scroller.last(),
            KeyCode::Char('q') | KeyCode::Esc | KeyCode::Char('?') => {
                return Ok(Some(self.close_action()));
            }
            _ => (),
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let area = popup_area(frame, area, Constraint::Percentage(90), Constraint::Percentage(90));

        // border
        let border = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Color::LightBlue)
            .title(top_title_line("titles.help", Style::default()));
        let inner = border.inner(area);
        frame.render_widget(border, area);

        // content
        let center_x = (inner.width as f32 * 0.35) as u16;
        let lines = Self::lines(&self.files, HELP_GAP, center_x);

        self.scroller.length(lines.len(), inner.height as usize);
        let max_width = lines.iter().map(Line::width).max().unwrap_or(0);
        self.horiz_scroller.length(max_width, usize::from(inner.width));
        let offset = (self.scroller.pos() as u16, self.horiz_scroller.pos() as u16);
        frame.render_widget(Paragraph::new(lines).scroll(offset), inner);

        // scrollbar
        self.scroller.render(frame, area);
        self.horiz_scroller.render_horizontal(frame, area.inner(Margin::new(1, 0)));

        Ok(())
    }
}

fn build_files(ctx: &ComponentContext) -> Vec<(Line<'static>, String)> {
    let runtime_path = runtime_path_for(&ctx.config_path);
    let config_files = match (ctx.config_path.file_name(), runtime_path.file_name()) {
        (Some(config), Some(runtime)) if ctx.config.runtime_config => {
            ctx.config_path.with_file_name(format!(
                "{{{},{}}}",
                config.to_string_lossy(),
                runtime.to_string_lossy()
            ))
        }
        _ => ctx.config_path.clone(),
    };
    let mut files = vec![(Line::raw("ui.tui_config"), abbreviate_home(&config_files).into_owned())];
    if let Some(path) = ctx.config.log_file.as_deref() {
        let path = absolute(path)
            .map_or_else(|_| path.to_owned(), |path| abbreviate_home(&path).into_owned());
        files.push((Line::raw("help.tui_log"), path));
    }
    #[cfg(core_manage)]
    {
        let names = if ctx.config.manage.is_some() {
            "{profiles/,overrides/,applied.json}"
        } else {
            "{profiles/,overrides/}"
        };
        let data = get_project_dir().data_local_dir().join(names);
        files.push((Line::raw("help.tui_management"), abbreviate_home(&data).into_owned()));

        let Some(manage) = &ctx.config.manage else { return files };
        let paths = manage.paths();
        for (key, path) in [
            ("help.mihomo_executable", &paths.core_path),
            ("help.mihomo_data_directory", &paths.data_dir),
            ("help.mihomo_configuration", &paths.config_path),
        ] {
            files.push((Line::raw(key), abbreviate_home(path).into_owned()));
        }
        if let ManageConfig::Direct(_) = manage
            && let Some(storage) = DirectPaths::for_current_user()
        {
            use const_format::concatcp;

            use crate::ui::symbols::dot;

            for (key, files_path) in super::manage::direct_storage_files(&storage) {
                let label = Line::from(vec![
                    Span::raw("service.direct_process"),
                    Span::raw(concatcp!(" ", dot::BLACK, " ")),
                    Span::raw(key),
                ]);
                files.push((label, files_path));
            }
        }
        #[cfg(target_os = "linux")]
        if let ManageConfig::Service(service) = manage {
            files.push((
                Line::raw("help.service_unit_install_path"),
                service.unit_path().display().to_string(),
            ));
        }
    }
    files
}

#[cfg(all(test, core_manage, target_os = "linux"))]
#[test]
fn management_files_follow_the_configured_mode() -> Result<()> {
    use std::sync::Arc;

    use crate::mihomo::{DirectConfig, MihomoPaths, ServiceConfig};

    let mut ctx = ComponentContext::test_ctx();
    let paths = MihomoPaths {
        core_path: "/usr/bin/mihomo".into(),
        data_dir: "/var/lib/mihomo".into(),
        config_path: "/etc/mihomo/custom.yaml".into(),
    };
    let mut files_for = |manage| {
        Arc::make_mut(&mut ctx.config).manage = manage;
        build_files(&ctx).into_iter().map(|(_, path)| path).collect::<Vec<_>>()
    };
    let disabled = files_for(None);
    assert!(disabled.iter().any(|path| path.ends_with("{profiles/,overrides/}")));
    assert!(!disabled.iter().any(|path| path.contains("applied.json")));

    let direct = files_for(Some(ManageConfig::Direct(DirectConfig {
        paths: paths.clone(),
        log_max_archives: 8,
    })));
    let service = files_for(Some(ManageConfig::Service(ServiceConfig {
        paths,
        unit_name: "custom.service".to_owned().try_into()?,
        starts_at_boot: false,
    })));
    for files in [&direct, &service] {
        assert!(files.iter().any(|path| path.ends_with("{profiles/,overrides/,applied.json}")));
        for expected in ["/usr/bin/mihomo", "/var/lib/mihomo", "/etc/mihomo/custom.yaml"] {
            assert!(files.iter().any(|path| path == expected));
        }
    }
    assert!(direct.iter().any(|path| path.contains("process.json")));
    assert!(!direct.iter().any(|path| path.ends_with(".service")));
    assert!(!service.iter().any(|path| path.contains("process.json")));
    assert!(service.iter().any(|path| path == "/etc/systemd/system/custom.service"));
    Ok(())
}
