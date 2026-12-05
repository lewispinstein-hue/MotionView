use std::io::Read;
use std::time::Instant;

use mv_proto::StreamDecoder;
use mv_serial::{Topic, UserSerialReader, REQUEST_BANNER};

pub const DEFAULT_BAUD: u32 = 115_200;
const CHUNK_BYTES: usize = 4096;

pub fn pump<R: Read>(
    mut source: R,
    sink: &mut dyn FnMut(String),
    stop: &dyn Fn() -> bool,
) -> std::io::Result<()> {
    let started = Instant::now();
    let mut topics = UserSerialReader::new();
    let mut decoder = StreamDecoder::new();
    let mut chunk = [0u8; CHUNK_BYTES];

    while !stop() {
        let read = match source.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };

        for record in topics.push(&chunk[..read]) {
            let record = match record {
                Ok(record) => record,
                Err(_) => continue,
            };
            match record.topic {
                Topic::Stdout => {
                    let elapsed = started.elapsed();
                    let text = decoder.push(&record.payload, elapsed);
                    for line in text.split_inclusive('\n') {
                        let trimmed = line.trim_end_matches(['\r', '\n']);
                        if !trimmed.is_empty() {
                            sink(trimmed.to_string());
                        }
                    }
                }
                Topic::Stderr => {
                    let text = String::from_utf8_lossy(&record.payload);
                    let trimmed = text.trim_end_matches(['\r', '\n']);
                    if !trimmed.is_empty() {
                        sink(trimmed.to_string());
                    }
                }
                Topic::KernelDebug | Topic::Other(_) => {}
            }
        }
    }

    Ok(())
}

pub fn banner_request() -> &'static [u8] {
    REQUEST_BANNER
}

#[cfg(feature = "native-serial")]
pub mod port {
    use super::*;
    use std::io::Write;
    use std::time::Duration;

    #[derive(Debug, Clone)]
    pub struct PortInfo {
        pub name: String,
        pub serial: Option<String>,
    }

    pub fn enumerate() -> Vec<PortInfo> {
        serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            .map(|port| PortInfo {
                name: port.port_name,
                serial: match port.port_type {
                    serialport::SerialPortType::UsbPort(info) => info.serial_number,
                    _ => None,
                },
            })
            .collect()
    }

    pub fn open(name: &str, baud: u32) -> Result<Box<dyn serialport::SerialPort>, String> {
        let mut port = serialport::new(name, baud)
            .timeout(Duration::from_millis(250))
            .open()
            .map_err(|error| format!("could not open {name}: {error}"))?;

        let _ = port.write_all(banner_request());
        let _ = port.flush();

        Ok(port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mv_proto::wire::*;

    fn v5_stream() -> Vec<u8> {
        let mut payload = Vec::new();
        write_u16(&mut payload, 1234);
        write_f32(&mut payload, 1.0);
        write_f32(&mut payload, 2.0);
        write_u16(&mut payload, 0x4000);
        payload.push(1);
        payload.push(2);
        let frame = encode_frame(
            encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, POSE_COMPACT),
            &payload,
        );

        let mut raw = b"sout".to_vec();
        raw.extend_from_slice(&frame);
        mv_proto::cobs::encode_with_delimiter(&raw)
    }

    #[test]
    fn pumps_a_decoded_pose_from_a_v5_stream() {
        let stream = std::io::Cursor::new(v5_stream());
        let mut lines = Vec::new();
        pump(stream, &mut |line| lines.push(line), &|| false).unwrap();
        assert_eq!(lines, vec!["[POSE],1234,1.00,2.00,90.00,1,2".to_string()]);
    }

    #[test]
    fn stops_when_asked() {
        let stream = std::io::Cursor::new(v5_stream());
        let mut count = 0;
        pump(stream, &mut |_| count += 1, &|| true).unwrap();
        assert_eq!(count, 0);
    }
}
