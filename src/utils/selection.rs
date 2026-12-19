use std::fmt::Display;
use std::io::{self, Write};

use anyhow::{Result, ensure};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use ratatui::backend::CrosstermBackend;
use ratatui::style::Style;
use ratatui::widgets::{Block, List, ListState};
use ratatui::{Terminal, TerminalOptions, Viewport};

struct RawMode;

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

pub fn select(prompt: &str, items: &[impl Display]) -> Result<Option<usize>> {
    ensure!(!items.is_empty(), "No choices available");
    enable_raw_mode()?;
    let raw = RawMode;
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(io::stderr()),
        TerminalOptions { viewport: Viewport::Inline(items.len().min(8) as u16 + 1) },
    )?;
    let mut state = ListState::default().with_selected(Some(0));
    let list = List::new(items.iter().map(ToString::to_string))
        .block(Block::new().title(format!("{prompt} (↑/↓, Enter, Esc)")))
        .highlight_symbol("› ")
        .highlight_style(Style::new().cyan().bold());
    let selected = loop {
        terminal.draw(|frame| {
            frame.render_stateful_widget(&list, frame.area(), &mut state);
        })?;
        let Event::Key(key) = event::read()? else { continue };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => state.select_previous(),
            KeyCode::Down | KeyCode::Char('j') => state.select_next(),
            KeyCode::Enter => break state.selected(),
            KeyCode::Esc | KeyCode::Char('q') => break None,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break None,
            _ => {}
        }
    };
    terminal.clear()?;
    // clear() restores the drawing cursor. Resume CLI output at the inline menu's origin.
    let origin = terminal.get_frame().area().as_position();
    terminal.set_cursor_position(origin)?;
    drop(terminal);
    drop(raw);
    io::stderr().flush()?;
    Ok(selected)
}
