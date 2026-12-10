use crate::cobs;

pub const MSG_TYPE_POSE: u8 = 0x01;
pub const MSG_TYPE_WPOINT: u8 = 0x02;
pub const MSG_TYPE_WATCH: u8 = 0x03;
pub const MSG_TYPE_ROSTER: u8 = 0x04;
pub const MSG_TYPE_LOG: u8 = 0x05;
pub const MSG_TYPE_START: u8 = 0x06;

pub const POSE_COMPACT: u8 = 0x00;
pub const POSE_RAW_VELOCITIES: u8 = 0x01;

pub const WPOINT_CREATED: u8 = 0x01;
pub const WPOINT_REACHED: u8 = 0x02;
pub const WPOINT_TIMEDOUT: u8 = 0x03;

pub const WATCH_NUMERIC: u8 = 0x00;
pub const WATCH_NUMERIC_TRIPPED: u8 = 0x01;
pub const WATCH_TEXT: u8 = 0x02;
pub const WATCH_TEXT_TRIPPED: u8 = 0x03;

pub const LOG_SOURCE_USER: u8 = 0x00;
pub const LOG_SOURCE_SYSTEM: u8 = 0x01;

pub const LEVEL_NONE: u8 = 0;
pub const LEVEL_DEBUG: u8 = 1;
pub const LEVEL_INFO: u8 = 2;
pub const LEVEL_WARN: u8 = 3;
pub const LEVEL_ERROR: u8 = 4;
pub const LEVEL_FATAL: u8 = 5;

pub const LEVEL_OVERRIDE: u8 = 7;

pub const POSE_PACKET_LEN: usize = 14;
pub const POSE_RAW_PACKET_LEN: usize = 20;

pub const WAYPOINT_CREATED_LEN: usize = 26;
pub const WAYPOINT_STATUS_LEN: usize = 4;
pub const WATCH_PACKET_LEN: usize = 8;
pub const WATCH_TEXT_HEADER_LEN: usize = 4;
pub const ROSTER_PACKET_LEN: usize = 26;
pub const LOG_HEADER_LEN: usize = 2;
pub const START_PACKET_LEN: usize = 9;
pub const START_LEGACY_LEN: usize = 4;

pub fn encode_header(level_bits: u8, msg_type: u8, sub_type: u8) -> u8 {
    let level = if level_bits == 0xFF {
        LEVEL_OVERRIDE
    } else {
        level_bits
    };
    ((msg_type & 0x07) << 5) | ((level & 0x07) << 2) | (sub_type & 0x03)
}

pub fn msg_type_of(header: u8) -> u8 {
    (header >> 5) & 0x07
}

pub fn level_bits_of(header: u8) -> u8 {
    (header >> 2) & 0x07
}

pub fn sub_type_of(header: u8) -> u8 {
    header & 0x03
}

pub fn encode_frame(header: u8, payload: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(payload.len() + 1);
    raw.push(header);
    raw.extend_from_slice(payload);
    cobs::encode_with_delimiter(&raw)
}

pub fn decode_theta(theta_raw: u16) -> f64 {
    theta_raw as f64 * (360.0 / 65536.0)
}

pub fn expected_payload_len(msg_type: u8, sub_type: u8) -> Option<usize> {
    match msg_type {
        MSG_TYPE_POSE => match sub_type {
            POSE_RAW_VELOCITIES => Some(POSE_RAW_PACKET_LEN),
            POSE_COMPACT => Some(POSE_PACKET_LEN),
            _ => None,
        },
        MSG_TYPE_WPOINT => match sub_type {
            WPOINT_CREATED => Some(WAYPOINT_CREATED_LEN),
            WPOINT_REACHED | WPOINT_TIMEDOUT => Some(WAYPOINT_STATUS_LEN),
            _ => None,
        },
        MSG_TYPE_WATCH => match sub_type {
            WATCH_NUMERIC | WATCH_NUMERIC_TRIPPED => Some(WATCH_PACKET_LEN),
            WATCH_TEXT | WATCH_TEXT_TRIPPED => Some(WATCH_TEXT_HEADER_LEN),
            _ => None,
        },
        MSG_TYPE_ROSTER => Some(ROSTER_PACKET_LEN),
        MSG_TYPE_LOG => Some(LOG_HEADER_LEN),
        MSG_TYPE_START => Some(START_PACKET_LEN),
        _ => None,
    }
}

pub fn level_name(level_bits: u8) -> &'static str {
    match level_bits {
        LEVEL_NONE => "NONE",
        LEVEL_DEBUG => "DEBUG",
        LEVEL_INFO => "INFO",
        LEVEL_WARN => "WARN",
        LEVEL_ERROR => "ERROR",
        LEVEL_FATAL => "FATAL",
        LEVEL_OVERRIDE => "OVERRIDE",
        _ => "INFO",
    }
}

pub fn read_u16(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([buf[at], buf[at + 1]])
}

pub fn read_u32(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

pub fn read_f32(buf: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

pub fn write_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn write_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn pack_theta(degrees: f64) -> u16 {
    if !degrees.is_finite() {
        return 0;
    }
    let mut normalized = degrees % 360.0;
    if normalized < 0.0 {
        normalized += 360.0;
    }
    (normalized * (65536.0 / 360.0)) as u16
}

pub fn pack_velocity(velocity: f64) -> i8 {
    if !velocity.is_finite() {
        return 0;
    }
    velocity.clamp(-127.0, 127.0).round() as i8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_layout_matches_cpp() {
        assert_eq!(encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, 0), 0x3C);

        assert_eq!(
            encode_header(LEVEL_INFO, MSG_TYPE_LOG, LOG_SOURCE_SYSTEM),
            0xA9
        );

        assert_eq!(encode_header(0xFF, MSG_TYPE_START, 0), 0xDC);
        assert_eq!(msg_type_of(0x3C), MSG_TYPE_POSE);
        assert_eq!(level_bits_of(0x3C), LEVEL_OVERRIDE);
        assert_eq!(sub_type_of(0x3C), 0);
    }

    #[test]
    fn theta_and_velocity_packing() {
        assert_eq!(pack_theta(90.0), 0x4000);
        assert_eq!(pack_theta(-90.0), 0xC000);
        assert_eq!(decode_theta(0x4000), 90.0);
        assert_eq!(pack_velocity(4.6), 5);
        assert_eq!(pack_velocity(-4.6), -5);
        assert_eq!(pack_velocity(300.0), 127);
        assert_eq!(pack_velocity(f64::NAN), 0);
    }
}
