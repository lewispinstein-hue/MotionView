use mv_proto::cobs;

pub const TOPIC_STDOUT: &[u8; 4] = b"sout";
pub const TOPIC_STDERR: &[u8; 4] = b"serr";
pub const TOPIC_KERNEL_DEBUG: &[u8; 4] = b"kdbg";

pub const REQUEST_BANNER: &[u8] = b"pRb";

pub const MAX_RECORD_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topic {
    Stdout,
    Stderr,
    KernelDebug,
    Other([u8; 4]),
}

impl Topic {
    fn from_bytes(bytes: &[u8]) -> Topic {
        let mut id = [0u8; 4];
        id.copy_from_slice(bytes);
        match &id {
            TOPIC_STDOUT => Topic::Stdout,
            TOPIC_STDERR => Topic::Stderr,
            TOPIC_KERNEL_DEBUG => Topic::KernelDebug,
            _ => Topic::Other(id),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub topic: Topic,
    pub payload: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    Cobs,
    Short,
}

#[derive(Debug, Default)]
pub struct UserSerialReader {
    buffer: Vec<u8>,
    dropped: u64,
}

impl UserSerialReader {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn dropped_bytes(&self) -> u64 {
        self.dropped
    }

    pub fn push(&mut self, data: &[u8]) -> Vec<Result<Record, FrameError>> {
        self.buffer.extend_from_slice(data);
        let mut out = Vec::new();

        while let Some(index) = self.buffer.iter().position(|&byte| byte == 0) {
            let frame: Vec<u8> = self.buffer.drain(..=index).collect();
            let body = &frame[..frame.len() - 1];
            if body.is_empty() {
                continue;
            }
            match cobs::decode(body) {
                Ok(raw) if raw.len() >= 4 => {
                    let topic = Topic::from_bytes(&raw[..4]);
                    out.push(Ok(Record {
                        topic,
                        payload: raw[4..].to_vec(),
                    }));
                }
                Ok(_) => out.push(Err(FrameError::Short)),
                Err(_) => out.push(Err(FrameError::Cobs)),
            }
        }

        if self.buffer.len() > MAX_RECORD_BYTES {
            let excess = self.buffer.len() - MAX_RECORD_BYTES;
            self.buffer.drain(..excess);
            self.dropped += excess as u64;
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(topic: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        raw.extend_from_slice(topic);
        raw.extend_from_slice(payload);
        cobs::encode_with_delimiter(&raw)
    }

    #[test]
    fn splits_two_records_in_one_chunk() {
        let mut chunk = wrap(TOPIC_STDOUT, b"hello");
        chunk.extend_from_slice(&wrap(TOPIC_STDERR, b"boom"));
        let records: Vec<Record> = UserSerialReader::new()
            .push(&chunk)
            .into_iter()
            .map(|record| record.unwrap())
            .collect();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].topic, Topic::Stdout);
        assert_eq!(records[0].payload, b"hello");
        assert_eq!(records[1].topic, Topic::Stderr);
    }

    #[test]
    fn reassembles_a_record_split_across_chunks() {
        let frame = wrap(TOPIC_STDOUT, b"abc");
        let mut reader = UserSerialReader::new();
        assert!(reader.push(&frame[..3]).is_empty());
        let records = reader.push(&frame[3..]);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].as_ref().unwrap().payload, b"abc");
    }

    #[test]
    fn reports_bad_records_without_stopping() {
        let mut reader = UserSerialReader::new();
        let mut chunk = vec![0x05, 0x01, 0x00];
        chunk.extend_from_slice(&wrap(TOPIC_STDOUT, b"ok"));
        let records = reader.push(&chunk);
        assert_eq!(records[0], Err(FrameError::Cobs));
        assert_eq!(records[1].as_ref().unwrap().payload, b"ok");
    }

    #[test]
    fn payload_may_contain_nul_bytes() {
        let payload = b"frame\0";
        let frame = wrap(TOPIC_STDOUT, payload);
        assert_eq!(frame.iter().filter(|&&byte| byte == 0).count(), 1);
        let records = UserSerialReader::new().push(&frame);
        assert_eq!(records[0].as_ref().unwrap().payload, payload);
    }
}
