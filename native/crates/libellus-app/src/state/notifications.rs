//! The notification centre behind the topbar bell.
//!
//! Every message the status line shows — a finished job, a refused command, a
//! failed open — is recorded here by [`crate::state::AppState::notify`], which
//! is the one place that writes both. The list is a session log, newest last,
//! capped at [`NOTIFICATION_LIMIT`]; it is not persisted, because it describes
//! what happened in this window rather than a history a file keeps.

/// How many notifications the centre keeps. Older entries fall off the front;
/// the list is a session log, not an archive.
pub const NOTIFICATION_LIMIT: usize = 50;

/// What a notification reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// Neutral information: a staged edit, a cleared list, a refusal.
    Info,
    /// A job that finished and wrote something.
    Success,
    /// A job, an open or a write that failed.
    Error,
}

impl NoticeKind {
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Info => "ℹ️",
            Self::Success => "✅",
            Self::Error => "⚠️",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Success => "Selesai",
            Self::Error => "Gagal",
        }
    }
}

/// One entry in the notification centre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeEntry {
    pub id: u64,
    pub kind: NoticeKind,
    pub message: String,
    /// Wall clock in milliseconds since the epoch, from the app's clock.
    pub at_ms: i64,
    pub read: bool,
}

/// The list itself. Plain data with no egui and no clock of its own, so the
/// cap and the unread count are testable without a window.
#[derive(Debug, Default)]
pub struct NotificationCenter {
    /// Oldest first; the dialog reverses it for display.
    entries: Vec<NoticeEntry>,
    next_id: u64,
}

impl NotificationCenter {
    /// Adds one notification and returns its id. An empty or whitespace-only
    /// message is not a notification and is ignored.
    pub fn push(
        &mut self,
        kind: NoticeKind,
        message: impl Into<String>,
        at_ms: i64,
    ) -> Option<u64> {
        let message = message.into();
        if message.trim().is_empty() {
            return None;
        }
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        self.entries.push(NoticeEntry {
            id,
            kind,
            message,
            at_ms,
            read: false,
        });
        if self.entries.len() > NOTIFICATION_LIMIT {
            let excess = self.entries.len() - NOTIFICATION_LIMIT;
            self.entries.drain(0..excess);
        }
        Some(id)
    }

    /// Oldest first. The dialog walks this in reverse so the newest is on top.
    pub fn entries(&self) -> &[NoticeEntry] {
        &self.entries
    }

    pub fn unread(&self) -> usize {
        self.entries.iter().filter(|entry| !entry.read).count()
    }

    pub fn mark_all_read(&mut self) {
        for entry in &mut self.entries {
            entry.read = true;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushing_keeps_the_newest_entries_up_to_the_cap() {
        let mut center = NotificationCenter::default();
        for index in 1..=(NOTIFICATION_LIMIT as i64 + 5) {
            center.push(NoticeKind::Info, format!("message {index}"), index);
        }
        assert_eq!(center.entries().len(), NOTIFICATION_LIMIT);
        assert_eq!(center.entries().first().map(|e| e.message.as_str()), Some("message 6"));
        let last = center.entries().last().expect("an entry");
        assert_eq!(last.message, format!("message {}", NOTIFICATION_LIMIT + 5));
        assert_eq!(last.id, NOTIFICATION_LIMIT as u64 + 5);
        assert_eq!(center.unread(), NOTIFICATION_LIMIT);
    }

    #[test]
    fn an_empty_message_is_not_recorded() {
        let mut center = NotificationCenter::default();
        assert_eq!(center.push(NoticeKind::Error, "", 1), None);
        assert_eq!(center.push(NoticeKind::Error, "   \n", 2), None);
        assert!(center.entries().is_empty());
    }

    #[test]
    fn reading_and_clearing() {
        let mut center = NotificationCenter::default();
        center.push(NoticeKind::Success, "Saved.", 1);
        center.push(NoticeKind::Error, "Failed.", 2);
        assert_eq!(center.unread(), 2);
        center.mark_all_read();
        assert_eq!(center.unread(), 0);
        assert!(center.entries().iter().all(|entry| entry.read));
        center.clear();
        assert!(center.entries().is_empty());
        assert_eq!(center.unread(), 0);
    }
}
