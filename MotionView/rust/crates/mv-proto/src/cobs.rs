pub const MAX_TEXT_BYTES: usize = 511;

pub const MAX_RAW_FRAME_BYTES: usize = 1 + 2 + MAX_TEXT_BYTES;

pub const MAX_ENCODED_FRAME_BYTES: usize = MAX_RAW_FRAME_BYTES + (MAX_RAW_FRAME_BYTES / 254) + 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CobsError {
    InteriorNul,
    TruncatedBlock,
}

impl std::fmt::Display for CobsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CobsError::InteriorNul => f.write_str("NUL inside a COBS frame"),
            CobsError::TruncatedBlock => f.write_str("truncated COBS block"),
        }
    }
}

impl std::error::Error for CobsError {}

pub fn encode_with_delimiter(raw: &[u8]) -> Vec<u8> {
    let mut out = encode(raw);
    out.push(0);
    out
}

pub fn encode(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 254 + 2);

    out.push(0);
    let mut code_index = 0usize;
    let mut code: u8 = 1;

    for &byte in raw {
        if byte == 0 {
            out[code_index] = code;
            code_index = out.len();
            out.push(0);
            code = 1;
        } else {
            out.push(byte);
            code = code.wrapping_add(1);
            if code == 0xFF {
                out[code_index] = code;
                code_index = out.len();
                out.push(0);
                code = 1;
            }
        }
    }

    out[code_index] = code;
    out
}

pub fn decode(frame: &[u8]) -> Result<Vec<u8>, CobsError> {
    let mut out = Vec::with_capacity(frame.len());
    let mut pos = 0usize;
    while pos < frame.len() {
        let code = frame[pos];
        if code == 0 {
            return Err(CobsError::InteriorNul);
        }
        let next = pos + code as usize;
        if next > frame.len() {
            return Err(CobsError::TruncatedBlock);
        }
        out.extend_from_slice(&frame[pos + 1..next]);
        pos = next;
        if code < 0xFF && pos < frame.len() {
            out.push(0);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_reference_vectors() {
        assert_eq!(encode(&[0x00]), vec![0x01, 0x01]);

        assert_eq!(encode(&[0x11, 0x00, 0x00]), vec![0x02, 0x11, 0x01, 0x01]);

        assert_eq!(encode(&[0x11, 0x22, 0x33]), vec![0x04, 0x11, 0x22, 0x33]);
    }

    #[test]
    fn round_trips_across_block_boundaries() {
        let mut raw = Vec::new();
        for i in 0..1024u32 {
            raw.push((i % 251) as u8);
            if i % 97 == 0 {
                raw.push(0);
            }
        }
        assert_eq!(decode(&encode(&raw)).unwrap(), raw);
    }

    #[test]
    fn rejects_interior_nul_and_truncation() {
        assert_eq!(decode(&[0x00, 0x01]), Err(CobsError::InteriorNul));
        assert_eq!(decode(&[0x05, 0x01]), Err(CobsError::TruncatedBlock));
    }
}
