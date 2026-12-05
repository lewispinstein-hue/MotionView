use crate::cobs::{self, CobsError};
use crate::render::{csv_line, fmt2, fmt_velocity_float, fmt_velocity_int};
use crate::roster::{Event, Roster};
use crate::timestamps::TimestampUnwrapper;
use crate::wire::*;

use std::time::Duration;

#[derive(Debug, Default)]
pub struct Decoder {
    pub timestamps: TimestampUnwrapper,
    pub roster: Roster,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn reset_run_state(&mut self) {
        self.roster.clear();
        self.timestamps = TimestampUnwrapper::new();
    }

    pub fn decode_raw(&mut self, raw: &[u8], now: Duration) -> Option<String> {
        if raw.is_empty() {
            return Some(String::new());
        }
        let header = raw[0];
        let payload = &raw[1..];
        let msg_type = msg_type_of(header);
        let level_bits = level_bits_of(header);
        let sub_type = sub_type_of(header);

        let expected = expected_payload_len(msg_type, sub_type)?;

        let is_variable = msg_type == MSG_TYPE_LOG
            || (msg_type == MSG_TYPE_WATCH && matches!(sub_type, WATCH_TEXT | WATCH_TEXT_TRIPPED));
        if is_variable {
            if payload.len() < expected {
                return None;
            }
        } else if msg_type == MSG_TYPE_WPOINT && sub_type == WPOINT_CREATED {
            if payload.len() != expected && payload.len() != expected + 1 {
                return None;
            }
        } else if msg_type == MSG_TYPE_START {
            if payload.len() != START_LEGACY_LEN && payload.len() != START_PACKET_LEN {
                return None;
            }
        } else if payload.len() != expected {
            return None;
        }

        match msg_type {
            MSG_TYPE_POSE => self.handle_pose(payload, sub_type, now),
            MSG_TYPE_WPOINT => self.handle_waypoint(payload, sub_type, now),
            MSG_TYPE_WATCH => self.handle_watch(payload, level_bits, sub_type, now),
            MSG_TYPE_ROSTER => self.handle_roster(payload, sub_type),
            MSG_TYPE_LOG => self.handle_log(payload, level_bits, sub_type, now),
            MSG_TYPE_START => self.handle_start(payload, now),
            _ => None,
        }
    }

    fn handle_pose(&mut self, payload: &[u8], sub_type: u8, now: Duration) -> Option<String> {
        let ts_raw = read_u16(payload, 0);
        let x = read_f32(payload, 2);
        let y = read_f32(payload, 6);
        let theta_raw = read_u16(payload, 10);
        let ts = self.timestamps.expand(ts_raw, now);

        let (left, right) = if sub_type == POSE_RAW_VELOCITIES {
            (
                fmt_velocity_float(read_f32(payload, 12)),
                fmt_velocity_float(read_f32(payload, 16)),
            )
        } else {
            (
                fmt_velocity_int(payload[12] as i8),
                fmt_velocity_int(payload[13] as i8),
            )
        };

        Some(csv_line(&[
            "[POSE]",
            &ts.to_string(),
            &fmt2(x),
            &fmt2(y),
            &fmt2(decode_theta(theta_raw) as f32),
            &left,
            &right,
        ]))
    }

    fn handle_waypoint(&mut self, payload: &[u8], sub_type: u8, now: Duration) -> Option<String> {
        if sub_type == WPOINT_CREATED {
            let ts = self.timestamps.expand(read_u16(payload, 0), now);
            let retriggerable =
                payload.len() > WAYPOINT_CREATED_LEN && payload[WAYPOINT_CREATED_LEN] != 0;
            return Some(self.roster.emit(Event::WaypointCreated {
                ts,
                id: read_u16(payload, 2),
                tar_x: read_f32(payload, 4),
                tar_y: read_f32(payload, 8),
                tar_theta_raw: read_u16(payload, 12),
                lin_tol: read_f32(payload, 14),
                theta_tol: read_f32(payload, 18),
                timeout: read_u32(payload, 22),
                retriggerable,
            }));
        }

        if matches!(sub_type, WPOINT_REACHED | WPOINT_TIMEDOUT) {
            let ts = self.timestamps.expand(read_u16(payload, 0), now);
            return Some(self.roster.emit(Event::WaypointStatus {
                ts,
                state: if sub_type == WPOINT_REACHED {
                    "REACHED"
                } else {
                    "TIMEDOUT"
                },
                id: read_u16(payload, 2),
            }));
        }

        None
    }

    fn handle_watch(
        &mut self,
        payload: &[u8],
        level_bits: u8,
        sub_type: u8,
        now: Duration,
    ) -> Option<String> {
        let level = level_name(level_bits);

        if matches!(sub_type, WATCH_NUMERIC | WATCH_NUMERIC_TRIPPED) {
            let ts = self.timestamps.expand(read_u16(payload, 0), now);
            return Some(self.roster.emit(Event::WatchNumeric {
                ts,
                level,
                id: read_u16(payload, 2),
                value: read_f32(payload, 4),
                tripped: sub_type == WATCH_NUMERIC_TRIPPED,
            }));
        }

        if matches!(sub_type, WATCH_TEXT | WATCH_TEXT_TRIPPED) {
            let ts = self.timestamps.expand(read_u16(payload, 0), now);
            let raw_text = String::from_utf8_lossy(&payload[4..]);

            let value = match raw_text.as_ref() {
                "t" => "true".to_string(),
                "f" => "false".to_string(),
                other => other.to_string(),
            };
            return Some(self.roster.emit(Event::WatchText {
                ts,
                level,
                id: read_u16(payload, 2),
                value,
                tripped: sub_type == WATCH_TEXT_TRIPPED,
            }));
        }

        None
    }

    fn handle_roster(&mut self, payload: &[u8], sub_type: u8) -> Option<String> {
        let id = read_u16(payload, 0);
        let name_bytes = &payload[2..26];
        let end = name_bytes
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name_bytes.len());
        let name = String::from_utf8_lossy(&name_bytes[..end]).into_owned();
        Some(self.roster.insert(id, name, sub_type == 0x01))
    }

    fn handle_log(
        &mut self,
        payload: &[u8],
        level_bits: u8,
        source: u8,
        now: Duration,
    ) -> Option<String> {
        let ts = self.timestamps.expand(read_u16(payload, 0), now);
        let body = match std::str::from_utf8(&payload[2..]) {
            Ok(text) => text.to_string(),
            Err(_) => String::from_utf8_lossy(&payload[2..]).into_owned(),
        };
        let message = if source == LOG_SOURCE_SYSTEM {
            format!("[MVLIB] {body}")
        } else {
            body
        };

        Some(format!("[LOG],{ts},{},{message}\n", level_name(level_bits)))
    }

    fn handle_start(&mut self, payload: &[u8], now: Duration) -> Option<String> {
        self.reset_run_state();
        if payload.len() == START_PACKET_LEN {
            let timestamp = read_u32(payload, 0);
            let provider = payload[4];
            let version = read_u32(payload, 5);
            let ts = self.timestamps.seed(timestamp, now);
            return Some(csv_line(&[
                "[START]",
                &ts.to_string(),
                &provider.to_string(),
                &version.to_string(),
            ]));
        }

        let ts = self.timestamps.seed(read_u32(payload, 0), now);
        Some(csv_line(&["[START]", &ts.to_string()]))
    }
}

pub fn parse_binary_frame(frame: &[u8], decoder: &mut Decoder, now: Duration) -> Option<String> {
    if frame.is_empty() {
        return Some(String::new());
    }

    let frame = match frame.split_last() {
        Some((0, rest)) => rest,
        _ => frame,
    };
    let raw = match cobs::decode(frame) {
        Ok(raw) => raw,
        Err(CobsError::InteriorNul) | Err(CobsError::TruncatedBlock) => return None,
    };
    if raw.is_empty() {
        return None;
    }
    decoder.decode_raw(&raw, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{pack_theta, pack_velocity};
    use std::time::Duration;

    fn now(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn pose_payload(ts: u16, x: f32, y: f32, theta_raw: u16, l: f64, r: f64) -> Vec<u8> {
        let mut p = Vec::new();
        write_u16(&mut p, ts);
        write_f32(&mut p, x);
        write_f32(&mut p, y);
        write_u16(&mut p, theta_raw);
        p.push(pack_velocity(l) as u8);
        p.push(pack_velocity(r) as u8);
        p
    }

    #[test]
    fn decodes_a_compact_pose_frame() {
        let mut decoder = Decoder::new();
        let frame = encode_frame(
            encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, POSE_COMPACT),
            &pose_payload(1000, 12.0, -3.5, 0x4000, 5.0, -5.0),
        );
        let line = parse_binary_frame(&frame, &mut decoder, now(0)).unwrap();
        assert_eq!(line, "[POSE],1000,12.00,-3.50,90.00,5,-5\n");
    }

    #[test]
    fn decodes_an_extended_pose_frame_with_non_finite_velocity() {
        let mut decoder = Decoder::new();
        let mut payload = Vec::new();
        write_u16(&mut payload, 42);
        write_f32(&mut payload, 1.0);
        write_f32(&mut payload, 2.0);
        write_u16(&mut payload, 0);
        write_f32(&mut payload, f32::NAN);
        write_f32(&mut payload, f32::INFINITY);
        let frame = encode_frame(
            encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, POSE_RAW_VELOCITIES),
            &payload,
        );
        let line = parse_binary_frame(&frame, &mut decoder, now(0)).unwrap();
        assert_eq!(line, "[POSE],42,1.00,2.00,0.00,NaN,Infinity\n");
    }

    #[test]
    fn decodes_start_then_roster_then_watch() {
        let mut decoder = Decoder::new();
        let mut start = Vec::new();
        write_u32(&mut start, 5000);
        start.push(3);
        write_u32(&mut start, 0x0003_0001);
        let start_frame = encode_frame(encode_header(LEVEL_OVERRIDE, MSG_TYPE_START, 0), &start);
        assert_eq!(
            parse_binary_frame(&start_frame, &mut decoder, now(0)).unwrap(),
            "[START],5000,3,196609\n"
        );

        let mut watch = Vec::new();
        write_u16(&mut watch, 5010);
        write_u16(&mut watch, 4);
        write_f32(&mut watch, 88.5);
        let watch_frame = encode_frame(
            encode_header(LEVEL_INFO, MSG_TYPE_WATCH, WATCH_NUMERIC),
            &watch,
        );
        assert_eq!(
            parse_binary_frame(&watch_frame, &mut decoder, now(10)).unwrap(),
            ""
        );

        let mut roster = Vec::new();
        write_u16(&mut roster, 4);
        let mut name = [0u8; 24];
        name[..13].copy_from_slice(b"Flywheel RPM\0");
        roster.extend_from_slice(&name);
        let roster_frame = encode_frame(encode_header(LEVEL_OVERRIDE, MSG_TYPE_ROSTER, 0), &roster);
        assert_eq!(
            parse_binary_frame(&roster_frame, &mut decoder, now(11)).unwrap(),
            "[WATCH],5010,INFO,4,Flywheel RPM,88.50\n"
        );
    }

    #[test]
    fn decodes_logs_with_system_prefix() {
        let mut decoder = Decoder::new();
        let mut payload = Vec::new();
        write_u16(&mut payload, 7);
        payload.extend_from_slice(b"SD card missing");
        let frame = encode_frame(
            encode_header(LEVEL_WARN, MSG_TYPE_LOG, LOG_SOURCE_SYSTEM),
            &payload,
        );
        assert_eq!(
            parse_binary_frame(&frame, &mut decoder, now(0)).unwrap(),
            "[LOG],7,WARN,[MVLIB] SD card missing\n"
        );
    }

    #[test]
    fn rejects_unknown_and_wrong_sized_frames() {
        let mut decoder = Decoder::new();

        let frame = encode_frame(0xE0, b"");
        assert!(parse_binary_frame(&frame, &mut decoder, now(0)).is_none());

        let frame = encode_frame(
            encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, POSE_COMPACT),
            &[0, 0, 0],
        );
        assert!(parse_binary_frame(&frame, &mut decoder, now(0)).is_none());
    }

    #[test]
    fn waypoint_accepts_the_optional_retriggerable_byte() {
        let mut decoder = Decoder::new();
        let mut roster = Vec::new();
        write_u16(&mut roster, 1);
        let mut name = [0u8; 24];
        name[..5].copy_from_slice(b"Goal\0");
        roster.extend_from_slice(&name);
        let roster_frame = encode_frame(encode_header(LEVEL_OVERRIDE, MSG_TYPE_ROSTER, 0), &roster);
        parse_binary_frame(&roster_frame, &mut decoder, now(0)).unwrap();

        let mut payload = Vec::new();
        write_u16(&mut payload, 9);
        write_u16(&mut payload, 1);
        write_f32(&mut payload, 10.0);
        write_f32(&mut payload, 20.0);
        write_u16(&mut payload, pack_theta(45.0));
        write_f32(&mut payload, 1.5);
        write_f32(&mut payload, 3.0);
        write_u32(&mut payload, 10_000);
        payload.push(1);
        let frame = encode_frame(
            encode_header(LEVEL_OVERRIDE, MSG_TYPE_WPOINT, WPOINT_CREATED),
            &payload,
        );
        assert_eq!(
            parse_binary_frame(&frame, &mut decoder, now(0)).unwrap(),
            "[WPOINT],9,CREATED,1,Goal,10.00,20.00,45.00,10000,1.50,3.00,1\n"
        );
    }
}
