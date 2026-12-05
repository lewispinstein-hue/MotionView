use crate::decode::{parse_binary_frame, Decoder};
use crate::wire::{
    expected_payload_len, msg_type_of, sub_type_of, MSG_TYPE_LOG, MSG_TYPE_WATCH, MSG_TYPE_WPOINT,
    WATCH_TEXT, WATCH_TEXT_TRIPPED, WPOINT_CREATED,
};

use std::time::Duration;

pub const MAX_STREAM_BUFFER_BYTES: usize = 256 * 1024;

const OVERSIZED_FRAME: &str = "[MotionView] discarded an oversized serial frame.\n";
const UNDELIMITED_DATA: &str = "[MotionView] discarded serial data without a frame delimiter.\n";

#[derive(Debug, Default)]
pub struct StreamDecoder {
    buffer: Vec<u8>,
    pub decoder: Decoder,
}

impl StreamDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
        self.decoder = Decoder::new();
    }

    pub fn push(&mut self, data: &[u8], now: Duration) -> String {
        self.buffer.extend_from_slice(data);
        let mut out = String::new();

        loop {
            if self.buffer.is_empty() {
                break;
            }

            let nul_index = self.buffer.iter().position(|&b| b == 0);
            let nl_index = self.buffer.iter().position(|&b| b == 10);

            let next_delimiter = match (nul_index, nl_index) {
                (Some(nul), Some(nl)) => Some(nul.min(nl)),
                (Some(nul), None) => Some(nul),
                (None, Some(nl)) => Some(nl),
                (None, None) => None,
            };

            if let Some(index) = next_delimiter {
                if index > MAX_STREAM_BUFFER_BYTES {
                    self.buffer.drain(..=index);
                    out.push_str(OVERSIZED_FRAME);
                    continue;
                }
            } else {
                if self.buffer.len() > MAX_STREAM_BUFFER_BYTES {
                    let drop = self.buffer.len() - MAX_STREAM_BUFFER_BYTES;
                    self.buffer.drain(..drop);
                    out.push_str(UNDELIMITED_DATA);
                }
                break;
            }

            let nul_index = match nul_index {
                Some(index) => index,
                None => {
                    let nl = nl_index.expect("delimiter present");
                    let candidate: Vec<u8> = self.buffer[..=nl].to_vec();
                    if !could_be_binary_frame(&self.buffer) && looks_like_text_line(&candidate) {
                        self.buffer.drain(..=nl);
                        out.push_str(&decode_text(&candidate));
                        continue;
                    }
                    if self.buffer.len() > MAX_STREAM_BUFFER_BYTES {
                        let drop = self.buffer.len() - MAX_STREAM_BUFFER_BYTES;
                        self.buffer.drain(..drop);
                        out.push_str(UNDELIMITED_DATA);
                    }
                    break;
                }
            };

            let frame: Vec<u8> = self.buffer[..nul_index].to_vec();
            let parsed = parse_binary_frame(&frame, &mut self.decoder, now);

            if let Some(text) = parsed {
                self.buffer.drain(..=nul_index);
                out.push_str(&text);
                continue;
            }

            if let Some(nl) = nl_index {
                if nl < nul_index {
                    let chunk: Vec<u8> = self.buffer[..=nl].to_vec();
                    self.buffer.drain(..=nl);
                    out.push_str(&decode_text(&chunk));
                    continue;
                }
            }

            self.buffer.drain(..=nul_index);
            if looks_like_damaged_telemetry(&frame) {
                out.push_str(&format!(
                    "[MotionView] discarded a corrupted telemetry frame ({} bytes).\n",
                    frame.len()
                ));
            } else {
                out.push_str(&hex_dump(&frame));
            }
        }

        out
    }
}

pub fn could_be_binary_frame(prefix: &[u8]) -> bool {
    if prefix.is_empty() {
        return true;
    }

    if prefix[0] < 2 {
        return false;
    }
    if prefix.len() < 2 {
        return true;
    }

    let header = prefix[1];
    let msg_type = msg_type_of(header);
    let sub_type = sub_type_of(header);
    let expected = match expected_payload_len(msg_type, sub_type) {
        Some(len) => len,
        None => return false,
    };

    let variable = msg_type == MSG_TYPE_LOG
        || (msg_type == MSG_TYPE_WATCH && matches!(sub_type, WATCH_TEXT | WATCH_TEXT_TRIPPED));
    let mut max_payload = if variable {
        MAX_STREAM_BUFFER_BYTES - 1
    } else {
        expected
    };
    if msg_type == MSG_TYPE_WPOINT && sub_type == WPOINT_CREATED {
        max_payload += 1;
    }

    let mut raw_len = 0usize;
    let mut pos = 0usize;
    while pos < prefix.len() {
        let code = prefix[pos];
        if code == 0 {
            return false;
        }
        raw_len += code as usize - 1;
        if raw_len > max_payload + 1 {
            return false;
        }
        pos += code as usize;
        if pos >= prefix.len() {
            return true;
        }
        if code < 0xFF {
            raw_len += 1;
        }
    }
    raw_len <= max_payload + 1
}

fn looks_like_text_line(chunk: &[u8]) -> bool {
    match std::str::from_utf8(chunk) {
        Ok(text) => text
            .chars()
            .all(|ch| ch == '\r' || ch == '\n' || ch == '\t' || ch as u32 >= 0x20),
        Err(_) => false,
    }
}

fn looks_like_damaged_telemetry(frame: &[u8]) -> bool {
    if frame.len() < 2 || frame[0] < 2 || frame[0] as usize > frame.len() {
        return false;
    }
    let header = frame[1];
    expected_payload_len(msg_type_of(header), sub_type_of(header)).is_some()
}

fn decode_text(chunk: &[u8]) -> String {
    String::from_utf8_lossy(chunk).into_owned()
}

fn hex_dump(frame: &[u8]) -> String {
    let mut out = String::new();
    for (index, byte) in frame.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{byte:02X}"));
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::*;

    fn now(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn pose_frame() -> Vec<u8> {
        let mut payload = Vec::new();
        write_u16(&mut payload, 1000);
        write_f32(&mut payload, 12.0);
        write_f32(&mut payload, -3.5);
        write_u16(&mut payload, 0x4000);
        payload.push(5);
        payload.push(0xF8u8 as i8 as u8);
        encode_frame(
            encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, POSE_COMPACT),
            &payload,
        )
    }

    #[test]
    fn passes_plain_text_through_immediately() {
        let mut stream = StreamDecoder::new();

        assert_eq!(stream.push(b"banner text\n", now(0)), "banner text\n");
        assert_eq!(stream.push(b"second line\n", now(1)), "second line\n");
    }

    #[test]
    fn decodes_binary_after_text_in_one_chunk() {
        let mut stream = StreamDecoder::new();
        let mut chunk = b"hello\n".to_vec();
        chunk.extend_from_slice(&pose_frame());
        assert_eq!(
            stream.push(&chunk, now(0)),
            "hello\n[POSE],1000,12.00,-3.50,90.00,5,-8\n"
        );
    }

    #[test]
    fn newline_inside_a_binary_frame_does_not_split_it() {
        let mut payload = Vec::new();
        write_u16(&mut payload, 1);
        write_f32(&mut payload, f32::from_bits(0x0A00_0000));
        write_f32(&mut payload, 0.0);
        write_u16(&mut payload, 0);
        payload.push(0);
        payload.push(0);
        let frame = encode_frame(
            encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, POSE_COMPACT),
            &payload,
        );
        assert!(
            frame.contains(&10),
            "test frame must contain a newline byte"
        );

        let mut stream = StreamDecoder::new();
        let split = frame.iter().position(|&b| b == 10).unwrap() + 1;

        assert_eq!(stream.push(&frame[..split], now(0)), "");
        let rest = stream.push(&frame[split..], now(0));
        assert!(rest.starts_with("[POSE],"), "got {rest:?}");
    }

    #[test]
    fn reports_corrupted_frames_without_killing_the_stream() {
        let mut stream = StreamDecoder::new();

        let broken = [0x02u8, 0x3C, 0x01, 0x00];
        let output = stream.push(&broken, now(0));
        assert!(
            output.contains("corrupted telemetry frame"),
            "got {output:?}"
        );

        let output = stream.push(&pose_frame(), now(1));
        assert!(output.starts_with("[POSE],"), "got {output:?}");
    }

    #[test]
    fn hex_dumps_non_telemetry_binary() {
        let mut stream = StreamDecoder::new();

        let output = stream.push(&[0x01u8, 0xAB, 0xCD, 0x00], now(0));
        assert_eq!(output, "01 AB CD\n");
    }
}
