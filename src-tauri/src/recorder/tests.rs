use super::*;
use lm_engine::engine::EngineHandle;
use lm_protocol::{EngineCommand, EngineEvent};
use std::{
    thread,
    time::{Duration, Instant},
};

#[test]
fn selection_and_empty_transports() {
    assert_eq!(
        selection(vec![BusId::B1, BusId::A1, BusId::B1]),
        vec![BusId::A1, BusId::B1]
    );
    assert!(selection(vec![]).is_empty());
    let recorder = Recorder::default();
    assert!(recorder.load(None).is_err());
    assert!(!recorder.stop(MediaKind::Playback).unwrap().playing);
    assert!(!recorder.stop(MediaKind::Record).unwrap().recording);
}

// A simulated signal in the private graph. This must never be played on the desktop.
fn fixture(path: &Path, frames: u32, sample: impl Fn(u32) -> i16) {
    let size = frames * 4;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(48_000_u32.to_le_bytes());
    bytes.extend(192_000_u32.to_le_bytes());
    bytes.extend(4_u16.to_le_bytes());
    bytes.extend(16_u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    for i in 0..frames {
        let level = sample(i);
        bytes.extend(level.to_le_bytes());
        bytes.extend(level.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

fn private_graph() -> (EngineHandle, PathBuf) {
    assert_eq!(std::env::var("LM_TEST_DAEMON").as_deref(), Ok("1"));
    assert_eq!(std::env::var("PIPEWIRE_REMOTE").as_deref(), Ok("lm-test"));
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
    assert!(dir.join("lm-test").exists());
    let engine = lm_engine::engine::spawn();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let EngineEvent::State(s) = engine
            .evt_rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            if !s.buses.is_empty() {
                break;
            }
        }
    }
    (engine, dir)
}

#[test]
#[ignore = "requires the isolated daemon; run make test-audio"]
fn records_and_plays_through_selected_buses() {
    let (engine, dir) = private_graph();
    let recorder = Recorder::default();
    let input = dir.join("input.wav");
    let output = dir.join("mix.wav");
    // The opening marker should survive even when graph setup takes several cycles.
    fixture(&input, 48_000, |i| if i < 2400 { 900 } else { 200 });
    recorder.load(Some(input)).unwrap();
    recorder
        .record(
            engine.cmd_tx.clone(),
            vec![BusId::B1, BusId::B2],
            output.clone(),
        )
        .unwrap();
    assert!(recorder.load(Some(output.clone())).is_err());
    // Deliberately pass a stale selection from the second Start action.
    let s = recorder
        .play(engine.cmd_tx.clone(), vec![BusId::A2])
        .unwrap();
    assert!(s.recording && s.playing);
    assert_eq!(s.buses, [BusId::B1, BusId::B2]);
    assert!(recorder.routes(vec!["A999".parse().unwrap()]).is_err());
    assert_eq!(recorder.status().unwrap().buses, [BusId::B1, BusId::B2]);
    thread::sleep(Duration::from_millis(100));
    recorder.routes(vec![BusId::B2]).unwrap();
    recorder.routes(vec![BusId::A1, BusId::B2]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while recorder.status().unwrap().playing {
        assert!(Instant::now() < deadline, "playback did not finish");
        thread::sleep(Duration::from_millis(25));
    }
    let s = recorder.stop(MediaKind::Record).unwrap();
    assert_eq!(s.playback_error, None);
    assert_eq!(s.error, None);
    assert!(s.elapsed_ms > 500);
    assert_eq!(s.last_recording_path.as_ref(), Some(&output));
    let bytes = fs::read(&output).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    let data = bytes.windows(4).position(|s| s == b"data").unwrap() + 8;
    let opening_frames = bytes[data..]
        .chunks_exact(4)
        .filter(|p| {
            i16::from_le_bytes([p[0], p[1]]) > 1100 && i16::from_le_bytes([p[2], p[3]]) > 1100
        })
        .count();
    assert!(
        opening_frames >= 2390,
        "lost the opening marker: {opening_frames}/2400 stereo frames"
    );
    assert!(recorder
        .record(engine.cmd_tx.clone(), vec![BusId::B1], output.clone())
        .is_err());
    assert_eq!(fs::read(&output).unwrap(), bytes);
    recorder.load(None).unwrap();
    recorder
        .play(engine.cmd_tx.clone(), vec![BusId::A2])
        .unwrap();
    assert!(!recorder.stop(MediaKind::Playback).unwrap().playing);
    recorder.shutdown();
    engine.cmd_tx.send(EngineCommand::Shutdown).unwrap();
    engine.thread.join().unwrap();
}

fn assert_finalized_wav(output: &Path) {
    let data = fs::read(output).unwrap();
    let offset = data.windows(4).position(|chunk| chunk == b"data").unwrap() + 4;
    let bytes = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
    assert!(bytes > 0);
    assert_eq!(offset + 4 + bytes, data.len());
}

#[test]
#[ignore = "requires the isolated daemon; run make test-audio"]
fn reports_loss_of_all_routes() {
    use std::process::Command;
    use std::sync::mpsc;
    let (engine, dir) = private_graph();
    let recorder = Recorder::default();
    let input = dir.join("long.wav");
    let output = dir.join("interrupted.wav");
    fixture(&input, 48_000 * 15, |_| 200);
    recorder.load(Some(input)).unwrap();
    recorder
        .record(engine.cmd_tx.clone(), vec![BusId::B1], output.clone())
        .unwrap();
    recorder
        .play(engine.cmd_tx.clone(), vec![BusId::B2])
        .unwrap();

    // Disconnect the two real media nodes from the private graph behind the
    // transport's back, as if all the expected links disappeared mid-session.
    let snapshot = Command::new("pw-dump").output().unwrap();
    assert!(snapshot.status.success());
    let objects: Vec<serde_json::Value> = serde_json::from_slice(&snapshot.stdout).unwrap();
    for (kind, label) in [
        (MediaKind::Record, "record"),
        (MediaKind::Playback, "playback"),
    ] {
        let prefix = format!("lm.media.{label}.{}.", std::process::id());
        let node = objects
            .iter()
            .filter_map(|o| o["info"]["props"]["node.name"].as_str())
            .find(|name| name.starts_with(&prefix))
            .unwrap();
        let (reply, ack) = mpsc::channel();
        engine
            .cmd_tx
            .send(EngineCommand::SetMediaRoutes {
                node: node.to_owned(),
                kind,
                buses: Vec::new(),
                reply,
            })
            .unwrap();
        ack.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(9);
    let final_state = loop {
        let state = recorder.status().unwrap();
        if !state.recording && !state.playing {
            break state;
        }
        assert!(
            Instant::now() < deadline,
            "disconnected transports never stopped"
        );
        thread::sleep(Duration::from_millis(50));
    };
    assert!(final_state.error.is_some());
    assert!(final_state.playback_error.is_some());
    assert_finalized_wav(&output);
    engine.cmd_tx.send(EngineCommand::Shutdown).unwrap();
    engine.thread.join().unwrap();
}

#[test]
#[ignore = "requires the isolated daemon; run make test-audio"]
fn detects_stalled_capture_while_links_exist() {
    let (engine, dir) = private_graph();
    let recorder = Recorder::default();
    let output = dir.join("stalled.wav");
    recorder
        .record(engine.cmd_tx.clone(), vec![BusId::B1], output.clone())
        .unwrap();
    // Only suspend a direct child of this isolated test carrying its unique
    // recording node. The PipeWire node and its links remain registered.
    let needle = format!("node.name = lm.media.record.{}.", std::process::id());
    let pid = fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(Result::ok)
        .filter_map(|task| fs::read_to_string(task.path().join("children")).ok())
        .flat_map(|children| {
            children
                .split_whitespace()
                .filter_map(|p| p.parse::<i32>().ok())
                .collect::<Vec<_>>()
        })
        .find(|p| {
            fs::read(format!("/proc/{p}/cmdline"))
                .ok()
                .is_some_and(|bytes| {
                    bytes.starts_with(b"pw-record\0")
                        && String::from_utf8_lossy(&bytes).contains(&needle)
                })
        })
        .expect("missing private recording child");
    assert_eq!(unsafe { libc::kill(pid, libc::SIGSTOP) }, 0);
    let deadline = Instant::now() + Duration::from_secs(9);
    let state = loop {
        let state = recorder.status().unwrap();
        if !state.recording {
            break state;
        }
        assert!(Instant::now() < deadline, "stalled capture never stopped");
        thread::sleep(Duration::from_millis(50));
    };
    assert!(state.error.unwrap().contains("No recording frames"));
    assert_finalized_wav(&output);
    engine.cmd_tx.send(EngineCommand::Shutdown).unwrap();
    engine.thread.join().unwrap();
}

#[test]
#[ignore = "requires the isolated daemon; run make test-audio"]
fn records_silence_without_ever_selecting_a_bus() {
    let (engine, dir) = private_graph();
    let recorder = Recorder::default();
    let output = dir.join("silence.wav");
    recorder
        .record(engine.cmd_tx.clone(), Vec::new(), output.clone())
        .unwrap();
    // An unlinked stream can publish its first buffer and then get suspended.
    // Check the actual PCM duration well beyond that initial buffer.
    thread::sleep(Duration::from_millis(1100));
    let saved = recorder.stop(MediaKind::Record).unwrap();
    assert_eq!(saved.error, None);
    assert_eq!(saved.last_recording_path.as_ref(), Some(&output));
    assert!(saved.elapsed_ms >= 1000);
    assert_finalized_wav(&output);
    let data = fs::read(output).unwrap();
    let offset = data.windows(4).position(|chunk| chunk == b"data").unwrap() + 8;
    assert!(data[offset..].iter().all(|byte| *byte == 0));
    engine.cmd_tx.send(EngineCommand::Shutdown).unwrap();
    engine.thread.join().unwrap();
}

#[test]
#[ignore = "requires the isolated daemon; run make test-audio"]
fn keeps_the_timeline_from_an_empty_start() {
    check_silent_sections(Vec::new(), "from-empty");
}

#[test]
#[ignore = "requires the isolated daemon; run make test-audio"]
fn keeps_the_timeline_after_deselecting_the_initial_route() {
    check_silent_sections(vec![BusId::B1], "from-connected");
}

fn check_silent_sections(initial: Vec<BusId>, name: &str) {
    let (engine, dir) = private_graph();
    let recorder = Recorder::default();
    let input = dir.join("timeline.wav");
    let output = dir.join(format!("{name}.wav"));
    // Mark every second with a different amplitude. Resuming an old playback
    // position or omitting a stretch of silent WAV frames is measurable.
    fixture(&input, 48_000 * 9, |i| 500 + 100 * (i / 48_000) as i16);
    recorder.load(Some(input)).unwrap();
    recorder
        .record(engine.cmd_tx.clone(), initial.clone(), output.clone())
        .unwrap();
    let active = recorder
        .play(engine.cmd_tx.clone(), vec![BusId::A1])
        .unwrap();
    assert!(active.playing && active.recording && active.buses == initial);
    thread::sleep(Duration::from_millis(350));
    recorder.routes(vec![BusId::B1]).unwrap();
    thread::sleep(Duration::from_millis(400));
    recorder.routes(vec![]).unwrap();
    thread::sleep(Duration::from_millis(6100));
    let active = recorder.status().unwrap();
    assert!(active.playing && active.recording && active.buses.is_empty());
    recorder.routes(vec![BusId::B2]).unwrap();
    thread::sleep(Duration::from_millis(400));
    recorder.routes(vec![]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while recorder.status().unwrap().playing {
        assert!(
            Instant::now() < deadline,
            "silent playback did not reach EOF on time"
        );
        thread::sleep(Duration::from_millis(40));
    }
    let final_state = recorder.stop(MediaKind::Record).unwrap();
    assert_eq!(final_state.error, None);
    assert_eq!(final_state.playback_error, None);
    assert!(
        (8900..9900).contains(&final_state.elapsed_ms),
        "WAV length: {} ms",
        final_state.elapsed_ms
    );
    assert_finalized_wav(&output);
    let bytes = fs::read(output).unwrap();
    let offset = bytes.windows(4).position(|c| c == b"data").unwrap() + 8;
    let frame = |i: usize| {
        let p = offset + i * 4;
        i16::from_le_bytes(bytes[p..p + 2].try_into().unwrap())
    };
    let n = (bytes.len() - offset) / 4;
    let first = (0..n).find(|&i| frame(i) > 400).unwrap();
    let second = (0..n).find(|&i| frame(i) >= 1050).unwrap();
    if initial.is_empty() {
        assert!(first >= 48_000 / 4, "empty start did not record silence");
    }
    assert!(
        second - first > 48_000 * 6,
        "silent gap missing from recorded timeline"
    );
    assert!((first + 48_000..first + 5 * 48_000).all(|i| frame(i) == 0));
    assert!((second + 48_000..n).all(|i| frame(i) == 0));
    engine.cmd_tx.send(EngineCommand::Shutdown).unwrap();
    engine.thread.join().unwrap();
}
