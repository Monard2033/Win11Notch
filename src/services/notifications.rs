use crate::state::{AppState, NoticeKind};

const MAX_INBOX_ITEMS: usize = 50;

/// Record a notification in the inbox (capped at 50 items) and mirror to the Island if enabled.
pub fn push(
    state: &AppState,
    app: impl Into<String>,
    title: impl Into<String>,
    body: impl Into<String>,
    kind: NoticeKind,
) {
    if let Ok(mut s) = state.lock() {
        s.push_notification(app, title, body, kind);
        if s.notifications.len() > MAX_INBOX_ITEMS {
            s.notifications.truncate(MAX_INBOX_ITEMS);
        }
    }
}

/// Display a transient pill notice in the Island without adding it to the notification inbox.
pub fn push_toast(
    state: &AppState,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    value: Option<f32>,
    kind: NoticeKind,
) {
    if let Ok(mut s) = state.lock() {
        s.push_notice(title, subtitle, value, kind);
    }
}

/// Expire the active transient notice if its deadline has elapsed.
pub fn tick_notice_expiry(state: &AppState) -> bool {
    if let Ok(mut s) = state.lock() {
        return s.expire_notice_if_needed();
    }
    false
}

/// Dismiss a single notification from the inbox by its unique ID.
pub fn dismiss_by_id(state: &AppState, id: u64) {
    if let Ok(mut s) = state.lock() {
        let before = s.notifications.len();
        s.notifications.retain(|n| n.id != id);
        if s.notifications.len() != before {
            s.dirty_island = true;
        }
    }
}

/// Clear the currently displayed transient Island notice immediately.
pub fn dismiss_active_notice(state: &AppState) {
    if let Ok(mut s) = state.lock() {
        if s.active_notice.is_some() {
            s.active_notice = None;
            s.dirty_island = true;
        }
    }
}

/// Clear all notifications from the inbox and dismiss any active notice.
pub fn clear_all(state: &AppState) {
    if let Ok(mut s) = state.lock() {
        s.notifications.clear();
        s.active_notice = None;
        s.dirty_island = true;
    }
}

/// Number of notifications currently stored in the inbox.
pub fn unread_count(state: &AppState) -> usize {
    state.lock().map(|s| s.notifications.len()).unwrap_or(0)
}
