use std::io;

use ratatui::layout::Constraint;
use ratatui::text::{Line, Text};
use tokio::sync::mpsc::Sender;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MsgBoxSize {
    pub width: Constraint,
    pub height: Constraint,
}

impl MsgBoxSize {
    pub const fn new(width: Constraint, height: Constraint) -> Self {
        Self { width, height }
    }

    /// Percentage size for the common case, clamped to `1..=100`.
    pub fn percent(width: u16, height: u16) -> Self {
        Self::new(
            Constraint::Percentage(width.clamp(1, 100)),
            Constraint::Percentage(height.clamp(1, 100)),
        )
    }
}

impl Default for MsgBoxSize {
    fn default() -> Self {
        Self::percent(80, 75)
    }
}

/// Visual variant of a message box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsgBoxKind {
    Info,
    Error,
    Confirm,
}

/// Message-box content.
#[derive(Debug, Clone)]
pub enum MsgBoxBody {
    /// Plain text, borrowed while rendering.
    Plain(Box<str>),
    /// Pre-formatted styled lines, cloned while rendering.
    Lines(Vec<Line<'static>>),
}

impl MsgBoxBody {
    /// Text for rendering.
    pub fn text(&self) -> Text<'_> {
        match self {
            Self::Plain(content) => Text::from(content.as_ref()),
            Self::Lines(lines) => Text::from(lines.as_slice()),
        }
    }
}

/// A message-box popup request.
///
/// A new request replaces the one on display; dropping a request whose confirmation is still
/// pending cancels the operation waiting for it.
#[derive(Debug, Clone)]
pub struct MsgBoxRequest {
    /// Catalog key rendered as the popup title.
    pub title: &'static str,
    pub body: MsgBoxBody,
    pub size: MsgBoxSize,
    pub kind: MsgBoxKind,
    /// `Some` renders confirm keys and sends on confirm; dropping it cancels the caller.
    pub approve: Option<Sender<()>>,
}

impl MsgBoxRequest {
    /// A plain message with dismiss keys only.
    pub fn message(
        kind: MsgBoxKind,
        title: &'static str,
        body: impl AsRef<str>,
        size: MsgBoxSize,
    ) -> Self {
        Self { title, body: MsgBoxBody::Plain(body.as_ref().into()), size, kind, approve: None }
    }

    /// A confirmation dialog: `y` sends on `approve`, any other close key cancels it.
    pub fn confirm(
        title: &'static str,
        body: Vec<Line<'static>>,
        size: MsgBoxSize,
        approve: Sender<()>,
    ) -> Self {
        Self {
            title,
            body: MsgBoxBody::Lines(body),
            size,
            kind: MsgBoxKind::Confirm,
            approve: Some(approve),
        }
    }
}

impl From<(MsgBoxKind, AppMessage)> for MsgBoxRequest {
    fn from((kind, message): (MsgBoxKind, AppMessage)) -> Self {
        Self::message(
            kind,
            message.title,
            message.message.as_ref(),
            message.msg_box_size.unwrap_or_default(),
        )
    }
}

#[derive(Debug, Clone)]
pub struct AppMessage {
    /// Catalog key rendered as the popup title.
    pub title: &'static str,
    /// Final display text.
    /// Producers should localize deterministic UI copy before sending;
    /// lower-layer diagnostics may remain English.
    pub message: Box<str>,
    pub msg_box_size: Option<MsgBoxSize>,
}

impl AppMessage {
    pub fn msg_box_size(mut self, percent_x: u16, percent_y: u16) -> Self {
        self.msg_box_size = Some(MsgBoxSize::percent(percent_x, percent_y));
        self
    }
}

impl From<(&'static str, &str)> for AppMessage {
    fn from(value: (&'static str, &str)) -> Self {
        Self { title: value.0, message: value.1.to_string().into_boxed_str(), msg_box_size: None }
    }
}

impl From<(&'static str, String)> for AppMessage {
    fn from(value: (&'static str, String)) -> Self {
        Self { title: value.0, message: value.1.into_boxed_str(), msg_box_size: None }
    }
}

impl From<(&'static str, anyhow::Error)> for AppMessage {
    fn from(value: (&'static str, anyhow::Error)) -> Self {
        Self {
            title: value.0,
            message: format!("{:?}", value.1).into_boxed_str(),
            msg_box_size: None,
        }
    }
}

impl From<(&'static str, io::Error)> for AppMessage {
    fn from(value: (&'static str, io::Error)) -> Self {
        Self {
            title: value.0,
            message: format!("{:?}", value.1).into_boxed_str(),
            msg_box_size: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_msg_box_size_clamps_percentages() {
        assert_eq!(
            MsgBoxSize::percent(0, 101),
            MsgBoxSize::new(Constraint::Percentage(1), Constraint::Percentage(100))
        );
    }

    #[test]
    fn test_app_message_msg_box_size_builder() {
        let message = AppMessage::from(("Title", "content")).msg_box_size(40, 25);

        assert_eq!(
            message.msg_box_size,
            Some(MsgBoxSize::new(Constraint::Percentage(40), Constraint::Percentage(25)))
        );
    }
}
