use super::{menu_rows, DeliveryIssue};

pub(super) fn blocker(rows: &[String]) -> Option<DeliveryIssue> {
    let text = menu_rows(rows, |_| false);
    (text.last().is_some_and(|line| line.starts_with("enter to confirm") && line.contains("esc to cancel"))
            && text.iter().any(|line| line=="no, exit")
            && text.iter().any(|line| line=="yes, i trust this folder")).then_some(DeliveryIssue::Trust)
}
