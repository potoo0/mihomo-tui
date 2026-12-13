use ratatui::layout::Constraint;
use ratatui::text::Line;
use tokio::sync::mpsc::{UnboundedSender, channel};

use crate::app::action::Action;
use crate::app::message::{MsgBoxRequest, MsgBoxSize};
use crate::mihomo::BinaryIdentity;

pub(super) async fn confirm_mihomo_trust(
    actions: &UnboundedSender<Action>,
    identity: &BinaryIdentity,
) -> bool {
    let (approve, mut result) = channel(1);
    let body = identity.to_string().lines().map(|line| Line::from(line.to_owned())).collect();
    let request = MsgBoxRequest::confirm(
        "titles.trust_mihomo",
        body,
        MsgBoxSize::new(Constraint::Percentage(80), Constraint::Length(15)),
        approve,
    );
    actions.send(Action::MsgBox(request)).is_ok() && result.recv().await.is_some()
}
