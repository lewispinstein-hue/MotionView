use std::time::{Duration, Instant};

use mv_proto::wire::*;
use mv_proto::StreamDecoder;

fn push_roster(out: &mut Vec<u8>, id: u16, name: &str) {
    let mut payload = Vec::new();
    write_u16(&mut payload, id);
    let mut bytes = [0u8; 24];
    let raw = name.as_bytes();
    let n = raw.len().min(23);
    bytes[..n].copy_from_slice(&raw[..n]);
    payload.extend_from_slice(&bytes);
    out.extend_from_slice(&encode_frame(
        encode_header(LEVEL_OVERRIDE, MSG_TYPE_ROSTER, 0),
        &payload,
    ));
}

fn push_waypoint_created(out: &mut Vec<u8>, ts: u16) {
    let mut payload = Vec::new();
    write_u16(&mut payload, ts);
    write_u16(&mut payload, 2);
    write_f32(&mut payload, 48.0);
    write_f32(&mut payload, -24.0);
    write_u16(&mut payload, pack_theta(90.0));
    write_f32(&mut payload, 2.0);
    write_f32(&mut payload, 10.0);
    write_u32(&mut payload, 10_000);
    payload.push(0);
    out.extend_from_slice(&encode_frame(
        encode_header(LEVEL_OVERRIDE, MSG_TYPE_WPOINT, WPOINT_CREATED),
        &payload,
    ));
}

fn build_fixture(frames: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(frames * 20);

    push_roster(&mut out, 1, "Flywheel RPM");
    push_roster(&mut out, 2, "Goal Pickup");
    push_waypoint_created(&mut out, 0);

    for index in 0..frames {
        let ts = (index % 65_536) as u16;

        if index % 10 != 0 {
            let mut payload = Vec::new();
            write_u16(&mut payload, ts);
            write_f32(&mut payload, 12.0 + (index % 100) as f32 * 0.01);
            write_f32(&mut payload, -3.5);
            write_u16(&mut payload, 0x4000);
            payload.push(pack_velocity(34.0) as u8);
            payload.push(pack_velocity(-34.0) as u8);
            out.extend_from_slice(&encode_frame(
                encode_header(LEVEL_OVERRIDE, MSG_TYPE_POSE, POSE_COMPACT),
                &payload,
            ));
        } else if index % 100 == 0 {
            let mut payload = Vec::new();
            write_u16(&mut payload, ts);
            payload.extend_from_slice(b"auton stage 3 reached");
            out.extend_from_slice(&encode_frame(
                encode_header(LEVEL_INFO, MSG_TYPE_LOG, LOG_SOURCE_USER),
                &payload,
            ));
        } else {
            let mut payload = Vec::new();
            write_u16(&mut payload, ts);
            write_u16(&mut payload, 1);
            write_f32(&mut payload, 3_500.0 + (index % 50) as f32);
            out.extend_from_slice(&encode_frame(
                encode_header(LEVEL_INFO, MSG_TYPE_WATCH, WATCH_NUMERIC),
                &payload,
            ));
        }

        if index % 500 == 0 {
            push_waypoint_created(&mut out, ts);
        }
    }

    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(String::as_str).unwrap_or("run");

    match mode {
        "gen" => {
            let path = args.get(2).expect("fixture path");
            let frames: usize = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(200_000);
            let bytes = build_fixture(frames);
            std::fs::write(path, &bytes).expect("write fixture");
            println!(
                "wrote {} bytes for {} frames -> {}",
                bytes.len(),
                frames,
                path
            );
        }
        "run" => {
            let path = args.get(2).expect("fixture path");
            let chunk = args
                .get(3)
                .and_then(|v| v.parse().ok())
                .unwrap_or(64 * 1024);
            let repeats: usize = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(5);
            let data = std::fs::read(path).expect("read fixture");

            let mut warm = StreamDecoder::new();
            for slice in data.chunks(chunk) {
                let _ = warm.push(slice, Duration::from_millis(0));
            }

            let mut elapsed: Vec<f64> = Vec::with_capacity(repeats);
            let mut emitted = 0usize;
            for _ in 0..repeats {
                let mut decoder = StreamDecoder::new();
                let mut ticks = Duration::ZERO;
                let started = Instant::now();
                emitted = 0;
                for slice in data.chunks(chunk) {
                    ticks += Duration::from_millis(1);
                    emitted += decoder.push(slice, ticks).len();
                }
                elapsed.push(started.elapsed().as_secs_f64());
            }
            elapsed.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let median = elapsed[elapsed.len() / 2];
            println!(
                "bytes={} bytes_per_s={:.0} mb_per_s={:.2} elapsed_ms={:.2} output_bytes={}",
                data.len(),
                data.len() as f64 / median,
                data.len() as f64 / median / 1_048_576.0,
                median * 1_000.0,
                emitted
            );
        }
        other => {
            eprintln!("unknown mode {other}");
            std::process::exit(2);
        }
    }
}
