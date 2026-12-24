//! What happened lately, for clients that ask with the number of the last event they know.
use crate::common::shell_protocol::{NoticeLevel, ServiceEvent, ShellResponse};
use crate::localization::{contains, message_values, tr};
use std::collections::VecDeque;

pub const HISTORY: usize = 512;

#[derive(Default)]
pub struct EventBuffer {
    pub next_seq: u64,
    items: VecDeque<ServiceEvent>,
}
impl EventBuffer {
    pub fn push(&mut self, mut event: ServiceEvent) {
        self.next_seq += 1;
        event.seq = self.next_seq;
        self.items.push_back(event);
        while self.items.len() > HISTORY {
            self.items.pop_front();
        }
    }
    pub fn after(&self, seq: u64) -> Vec<ServiceEvent> {
        self.items
            .iter()
            .filter(|event| event.seq > seq)
            .cloned()
            .collect()
    }
    pub fn response(&self, after_seq: u64) -> ShellResponse {
        let mut response = ShellResponse::ok("events");
        response.events = self.after(after_seq);
        response
            .values
            .insert("latest_seq".into(), self.next_seq.to_string());
        response
    }
}

pub fn notice(level: NoticeLevel, text: &str) -> ServiceEvent {
    let mut event = ServiceEvent::simple("notice");
    event.level = level;
    if contains(text) {
        event.text = tr(text);
        event.values.extend(message_values(text, &[]));
    } else {
        event.text = text.into();
    }
    event
}

pub fn message(ok: bool, id: &str) -> ShellResponse {
    let mut response = if ok {
        ShellResponse::ok(tr(id))
    } else {
        ShellResponse::error(tr(id))
    };
    response.values.extend(message_values(id, &[]));
    response
}
