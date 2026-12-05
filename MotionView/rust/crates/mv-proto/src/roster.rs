use std::collections::HashMap;

use crate::render::{csv_line, fmt2};
use crate::wire::decode_theta;

pub const MAX_PENDING_EVENTS_PER_ID: usize = 100;
pub const MAX_PENDING_IDS: usize = 1_024;
pub const MAX_PENDING_EVENTS_TOTAL: usize = 4_096;

#[derive(Debug, Clone)]
pub enum Event {
    WatchNumeric {
        ts: i64,
        level: &'static str,
        id: u16,
        value: f32,
        tripped: bool,
    },
    WatchText {
        ts: i64,
        level: &'static str,
        id: u16,
        value: String,
        tripped: bool,
    },
    WaypointCreated {
        ts: i64,
        id: u16,
        tar_x: f32,
        tar_y: f32,
        tar_theta_raw: u16,
        lin_tol: f32,
        theta_tol: f32,
        timeout: u32,
        retriggerable: bool,
    },
    WaypointStatus {
        ts: i64,
        state: &'static str,
        id: u16,
    },
}

impl Event {
    pub fn id(&self) -> u16 {
        match self {
            Event::WatchNumeric { id, .. }
            | Event::WatchText { id, .. }
            | Event::WaypointCreated { id, .. }
            | Event::WaypointStatus { id, .. } => *id,
        }
    }

    fn prefers_elevated(&self) -> bool {
        match self {
            Event::WatchNumeric { tripped, .. } | Event::WatchText { tripped, .. } => *tripped,
            _ => false,
        }
    }

    fn render(&self, label: &str) -> String {
        match self {
            Event::WatchNumeric {
                ts,
                level,
                id,
                value,
                ..
            } => csv_line(&[
                "[WATCH]",
                &ts.to_string(),
                level,
                &id.to_string(),
                label,
                &fmt2(*value),
            ]),
            Event::WatchText {
                ts,
                level,
                id,
                value,
                ..
            } => csv_line(&[
                "[WATCH]",
                &ts.to_string(),
                level,
                &id.to_string(),
                label,
                value,
            ]),
            Event::WaypointCreated {
                ts,
                id,
                tar_x,
                tar_y,
                tar_theta_raw,
                lin_tol,
                theta_tol,
                timeout,
                retriggerable,
            } => {
                let has_theta = !theta_tol.is_nan();
                let tar_theta = if has_theta {
                    fmt2(decode_theta(*tar_theta_raw) as f32)
                } else {
                    "NA".to_string()
                };
                let theta_tol_str = if has_theta {
                    fmt2(*theta_tol)
                } else {
                    "NA".to_string()
                };
                let timeout_str = if *timeout != 0 {
                    timeout.to_string()
                } else {
                    "NA".to_string()
                };
                csv_line(&[
                    "[WPOINT]",
                    &ts.to_string(),
                    "CREATED",
                    &id.to_string(),
                    label,
                    &fmt2(*tar_x),
                    &fmt2(*tar_y),
                    &tar_theta,
                    &timeout_str,
                    &fmt2(*lin_tol),
                    &theta_tol_str,
                    if *retriggerable { "1" } else { "0" },
                ])
            }
            Event::WaypointStatus { ts, state, id } => {
                csv_line(&["[WPOINT]", &ts.to_string(), state, &id.to_string(), label])
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Roster {
    default_labels: HashMap<u16, String>,
    elevated_labels: HashMap<u16, String>,
    pending: HashMap<u16, Vec<Event>>,
    pending_count: usize,
}

impl Roster {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.default_labels.clear();
        self.elevated_labels.clear();
        self.pending.clear();
        self.pending_count = 0;
    }

    fn label_for(&self, id: u16, prefer_elevated: bool) -> Option<String> {
        if prefer_elevated {
            if let Some(label) = self.elevated_labels.get(&id) {
                return Some(label.clone());
            }
        }
        self.default_labels.get(&id).cloned()
    }

    pub fn insert(&mut self, id: u16, name: String, elevated: bool) -> String {
        if elevated {
            self.elevated_labels.insert(id, name);
        } else {
            self.default_labels.insert(id, name);
        }
        self.flush(id)
    }

    pub fn emit(&mut self, event: Event) -> String {
        let id = event.id();
        match self.label_for(id, event.prefers_elevated()) {
            Some(label) => event.render(&label),
            None => {
                self.queue(id, event);
                String::new()
            }
        }
    }

    fn queue(&mut self, id: u16, event: Event) {
        if !self.pending.contains_key(&id) && self.pending.len() >= MAX_PENDING_IDS {
            return;
        }
        while self.pending_count >= MAX_PENDING_EVENTS_TOTAL {
            if !self.discard_oldest() {
                break;
            }
        }
        let queue = self.pending.entry(id).or_default();
        if queue.len() >= MAX_PENDING_EVENTS_PER_ID {
            queue.remove(0);
            self.pending_count -= 1;
        }
        queue.push(event);
        self.pending_count += 1;
    }

    fn discard_oldest(&mut self) -> bool {
        let mut ids: Vec<u16> = self.pending.keys().copied().collect();
        ids.sort_unstable();
        for candidate in ids {
            if let Some(queue) = self.pending.get_mut(&candidate) {
                if queue.is_empty() {
                    self.pending.remove(&candidate);
                    continue;
                }
                queue.remove(0);
                self.pending_count -= 1;
                if queue.is_empty() {
                    self.pending.remove(&candidate);
                }
                return true;
            }
        }
        false
    }

    fn flush(&mut self, id: u16) -> String {
        let queued = match self.pending.remove(&id) {
            Some(queued) if !queued.is_empty() => queued,
            _ => return String::new(),
        };

        let mut rendered = String::new();
        let mut remaining = Vec::new();
        let queued_len = queued.len();

        for event in queued {
            match self.label_for(id, event.prefers_elevated()) {
                Some(label) => rendered.push_str(&event.render(&label)),
                None => remaining.push(event),
            }
        }

        let kept = remaining.len();

        self.pending_count = self.pending_count.saturating_sub(queued_len - kept);
        if !remaining.is_empty() {
            self.pending.insert(id, remaining);
        }
        rendered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(id: u16, tripped: bool) -> Event {
        Event::WatchNumeric {
            ts: 10,
            level: "INFO",
            id,
            value: 3.5,
            tripped,
        }
    }

    #[test]
    fn holds_events_until_roster_arrives() {
        let mut roster = Roster::new();
        assert_eq!(roster.emit(watch(7, false)), "");
        let flushed = roster.insert(7, "Flywheel RPM".into(), false);
        assert_eq!(flushed, "[WATCH],10,INFO,7,Flywheel RPM,3.50\n");
    }

    #[test]
    fn prefers_elevated_label_when_tripped() {
        let mut roster = Roster::new();
        roster.insert(1, "battery".into(), false);
        roster.insert(1, "BATTERY LOW".into(), true);
        assert_eq!(
            roster.emit(watch(1, false)),
            "[WATCH],10,INFO,1,battery,3.50\n"
        );
        assert_eq!(
            roster.emit(watch(1, true)),
            "[WATCH],10,INFO,1,BATTERY LOW,3.50\n"
        );
    }

    #[test]
    fn waypoint_marks_missing_heading_as_na() {
        let mut roster = Roster::new();
        roster.insert(2, "Goal".into(), false);
        let created = Event::WaypointCreated {
            ts: 5,
            id: 2,
            tar_x: 48.0,
            tar_y: -24.0,
            tar_theta_raw: 0x2000,
            lin_tol: 2.0,
            theta_tol: f32::NAN,
            timeout: 0,
            retriggerable: false,
        };
        assert_eq!(
            roster.emit(created),
            "[WPOINT],5,CREATED,2,Goal,48.00,-24.00,NA,NA,2.00,NA,0\n"
        );
    }

    #[test]
    fn queue_is_bounded() {
        let mut roster = Roster::new();
        for _ in 0..(MAX_PENDING_EVENTS_PER_ID * 3) {
            roster.emit(watch(9, false));
        }
        assert_eq!(roster.pending_count, MAX_PENDING_EVENTS_PER_ID);
    }
}
