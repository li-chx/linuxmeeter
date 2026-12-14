//! Own the native media client, its engine routes, and the lifetime of its file.
use lm_protocol::{BusId, EngineCommand, MediaKind};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc, Arc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(super) type EngineSender = pipewire::channel::Sender<EngineCommand>;
const POLL: Duration = Duration::from_millis(30);
const GRAPH_POLL: Duration = Duration::from_millis(150);
const TIMEOUT: Duration = Duration::from_secs(5);
const BYTES_PER_MS: u64 = 192; // 48000 Hz, stereo s16.
static SESSION: AtomicU64 = AtomicU64::new(1);

pub(super) struct Run {
    started: Instant,
    stop: mpsc::Sender<()>,
    routes: Arc<Routes>,
    worker: JoinHandle<Result<u64, String>>,
}

impl Run {
    pub(super) fn start(
        kind: MediaKind,
        engine: EngineSender,
        path: PathBuf,
        buses: Vec<BusId>,
    ) -> Result<Self, String> {
        let (stop, control) = mpsc::channel();
        let (ready, connected) = mpsc::sync_channel(1);
        let label = match kind {
            MediaKind::Record => "record",
            MediaKind::Playback => "playback",
        };
        let node = format!(
            "lm.media.{label}.{}.{}",
            std::process::id(),
            SESSION.fetch_add(1, Ordering::Relaxed)
        );
        let routes = Arc::new(Routes {
            kind,
            node,
            engine,
            expects_link: AtomicBool::new(!buses.is_empty()),
        });
        let active = routes.clone();
        let worker = thread::Builder::new()
            .name(format!("mixer-{label}"))
            .spawn(move || {
                let result = active.run(&path, buses, &control, ready);
                // Release on natural EOF/failure even if status is never queried.
                active.clear();
                result
            })
            .map_err(|e| e.to_string())?;
        let started = match connected.recv() {
            Ok(time) => time,
            Err(_) => {
                return Err(worker
                    .join()
                    .ok()
                    .and_then(Result::err)
                    .unwrap_or_else(|| "Media worker stopped during startup".into()))
            }
        };
        Ok(Self {
            started,
            stop,
            routes,
            worker,
        })
    }
    pub(super) fn finished(&self) -> bool {
        self.worker.is_finished()
    }
    pub(super) fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    pub(super) fn finish(self) -> Result<u64, String> {
        let _ = self.stop.send(());
        self.worker
            .join()
            .unwrap_or_else(|_| Err("Media worker stopped unexpectedly".into()))
    }
    pub(super) fn set_shared_routes(
        active: [Option<&Self>; 2],
        buses: &[BusId],
    ) -> Result<(), String> {
        let mut sessions = active.into_iter().flatten();
        let Some(first) = sessions.next() else {
            return Ok(());
        };
        let nodes = std::iter::once(first)
            .chain(sessions)
            .map(|r| (r.routes.kind, r.routes.node.clone()))
            .collect();
        let (reply, ack) = mpsc::channel();
        first
            .routes
            .engine
            .send(EngineCommand::SetSharedMediaRoutes {
                nodes,
                buses: buses.to_vec(),
                reply,
            })
            .map_err(|_| "Audio engine is unavailable")?;
        ack.recv()
            .map_err(|_| "Audio engine stopped during route update")??;
        for r in active.into_iter().flatten() {
            r.routes
                .expects_link
                .store(!buses.is_empty(), Ordering::Release);
        }
        Ok(())
    }
}

struct Routes {
    kind: MediaKind,
    node: String,
    engine: EngineSender,
    expects_link: AtomicBool,
}

impl Routes {
    fn run(
        &self,
        path: &Path,
        buses: Vec<BusId>,
        control: &mpsc::Receiver<()>,
        ready: mpsc::SyncSender<Instant>,
    ) -> Result<u64, String> {
        // Declare every intended link before pw-play can produce its first frame.
        let (reply, ack) = mpsc::channel();
        self.send(buses, reply)?;
        ack.recv_timeout(TIMEOUT)
            .map_err(|_| "Audio engine did not acknowledge media routes")??;
        let file = open(path, self.kind)?;
        let mut ready = Some(ready);
        let result = process(self, &file, control, &mut ready);
        if self.kind == MediaKind::Record && ready.is_some() && result.is_err() {
            if let (Ok(ours), Ok(current)) = (file.metadata(), path.symlink_metadata()) {
                if (ours.dev(), ours.ino()) == (current.dev(), current.ino()) {
                    let _ = fs::remove_file(path);
                }
            }
        }
        result
    }

    fn send(
        &self,
        buses: Vec<BusId>,
        reply: mpsc::Sender<Result<(), String>>,
    ) -> Result<(), String> {
        self.engine
            .send(EngineCommand::SetMediaRoutes {
                kind: self.kind,
                node: self.node.clone(),
                buses,
                reply,
            })
            .map_err(|_| "Audio engine is unavailable".into())
    }
    fn clear(&self) {
        let (reply, _) = mpsc::channel();
        let _ = self.send(Vec::new(), reply);
    }
    fn ready(&self, require_link: bool) -> Result<bool, String> {
        let (reply, answer) = mpsc::channel();
        self.engine
            .send(EngineCommand::MediaReady {
                require_link,
                node: self.node.clone(),
                reply,
            })
            .map_err(|_| "Audio engine is unavailable")?;
        answer
            .recv_timeout(TIMEOUT)
            .map_err(|_| "Audio engine did not report the media link state".into())
    }
}

fn open(path: &Path, kind: MediaKind) -> Result<File, String> {
    match kind {
        MediaKind::Record => OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    "A file with that name already exists. Click Record again.".into()
                } else {
                    format!("Cannot create {}: {e}", path.display())
                }
            }),
        MediaKind::Playback => {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path)
                .map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
            if !file.metadata().map_err(|e| e.to_string())?.is_file() {
                return Err("Choose a regular audio file".into());
            }
            Ok(file)
        }
    }
}

fn spawn(routes: &Routes, file: &File, stderr: UnixStream) -> Result<Child, String> {
    let recording = routes.kind == MediaKind::Record;
    let binary = if recording { "pw-record" } else { "pw-play" };
    let mut cmd = Command::new(binary);
    // No policy-manager default links, even between bus changes. Expose DSP
    // channel ports for the engine in a graph with or without WirePlumber.
    let label = if recording { "recorder" } else { "player" };
    let always_process = recording || !routes.expects_link.load(Ordering::Relaxed);
    let class = routes.kind.node_class();
    let props = format!(
        "{{ node.name = {} media.class = {class} node.autoconnect = false node.dont-reconnect = true \
         node.dont-fallback = true node.always-process = {always_process} media.name = \"linuxmeeter {label}\" \
         adapter.auto-port-config = {{ mode = dsp monitor = false control = false position = preserve }} }}",
        routes.node
    );
    cmd.args(["--target", "0", "--properties", &props]);
    if recording {
        cmd.args([
            "--container",
            "wav",
            "--format",
            "s16",
            "--rate",
            "48000",
            "--channels",
            "2",
            "--channel-map",
            "FL,FR",
        ]);
    }
    cmd.arg("/proc/self/fd/0")
        .stdin(Stdio::from(file.try_clone().map_err(|e| e.to_string())?))
        .stdout(Stdio::null())
        .stderr(Stdio::from(OwnedFd::from(stderr)));
    let parent = std::process::id();
    // This dedicated worker owns and reaps the child. When the whole app dies,
    // SIGTERM lets pw-record close its seekable file and finalize the WAV header.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("Cannot start {binary}: {e}"))
}

/// A small, ephemeral diagnostic for a failed command. Binary output is
/// discarded. Neither a missing newline nor a still-open writer can block us.
#[derive(Default)]
struct Diagnostic {
    bytes: Vec<u8>,
    binary: bool,
}

impl Diagnostic {
    fn drain(&mut self, pipe: &mut UnixStream) {
        let mut chunk = [0_u8; 4096];
        // Even a continuously writing child must leave time for control and routes.
        for _ in 0..4 {
            let Ok(n) = pipe.read(&mut chunk) else { break };
            if n == 0 {
                break;
            }
            let data = &chunk[..n];
            if data
                .iter()
                .any(|&b| b.is_ascii_control() && !matches!(b, b'\n' | b'\r' | b'\t'))
            {
                self.binary = true;
                self.bytes.clear();
            }
            if !self.binary {
                let len = data.len().min(1024 - self.bytes.len());
                self.bytes.extend_from_slice(&data[..len]);
            }
        }
    }

    fn message(self) -> String {
        String::from_utf8(self.bytes)
            .unwrap_or_default()
            .trim()
            .to_owned()
    }
}

fn process(
    routes: &Routes,
    file: &File,
    stop: &mpsc::Receiver<()>,
    ready: &mut Option<mpsc::SyncSender<Instant>>,
) -> Result<u64, String> {
    let recording = routes.kind == MediaKind::Record;
    let (mut stderr, child_stderr) = UnixStream::pair().map_err(|e| e.to_string())?;
    stderr.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut child = spawn(routes, file, child_stderr)?;
    let mut diagnostics = Diagnostic::default();
    let launched = Instant::now();
    let mut next_graph_check = launched;
    let mut last_link = launched;
    let mut linked = false;
    let mut last_write = launched;
    let mut previous_len = 0;
    let reason = loop {
        diagnostics.drain(&mut stderr);
        match child.try_wait() {
            Ok(Some(exit)) if !recording && exit.success() => {
                // A short file can drain entirely between two status polls.
                if let Some(tx) = ready.take() {
                    let _ = tx.send(launched);
                }
                break Ok(());
            }
            Ok(Some(exit)) => break Err(format!("Media client stopped unexpectedly ({exit})")),
            Err(e) => break Err(format!("Could not check media client: {e}")),
            Ok(None) => (),
        }
        let len = if recording {
            match file.metadata() {
                Ok(info) => info.len(),
                Err(e) => break Err(format!("Cannot read recording size: {e}")),
            }
        } else {
            0
        };
        let now = Instant::now();
        let expects_link = routes.expects_link.load(Ordering::Acquire);
        if now >= next_graph_check {
            linked = match routes.ready(expects_link) {
                Ok(linked) => linked,
                Err(error) => break Err(error),
            };
            if linked {
                last_link = now;
            }
            next_graph_check = now + GRAPH_POLL;
        }
        if recording && len > previous_len {
            last_write = now;
            previous_len = len;
        }
        if ready.is_some() {
            // Regular files contribute bytes even when the bus contains silence.
            let has_frames = !recording || wav_data(file).is_some_and(|(pos, _)| len >= pos + 4);
            if linked && has_frames {
                if let Some(tx) = ready.take() {
                    let _ = tx.send(launched);
                }
            } else if now.duration_since(launched) >= TIMEOUT {
                break Err(
                    "The selected audio routes did not start. Check the bus connections.".into(),
                );
            }
        } else if now.duration_since(last_link) >= TIMEOUT {
            break Err(
                "Lost every selected bus connection for five seconds. Transport stopped.".into(),
            );
        } else if recording && now.duration_since(last_write) >= TIMEOUT {
            break Err("No recording frames arrived for five seconds. Recording stopped.".into());
        }
        if recording && len >= u64::from(u32::MAX) - 1024 * 1024 {
            break Err("Reached the WAV size limit; start a new recording".into());
        }
        if !matches!(
            stop.recv_timeout(POLL),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break Ok(());
        }
    };
    let final_status = finish_child(&mut child);
    diagnostics.drain(&mut stderr);
    let detail = diagnostics.message();
    if let Err(reason) = reason {
        return Err(if detail.is_empty() {
            reason
        } else {
            format!("{reason}: {detail}")
        });
    }
    let (status, requested) =
        final_status.map_err(|e| format!("Could not finish media stream: {e}"))?;
    // pw-cat returns 1 for intentional SIGTERM because a continuous stream
    // did not drain. Validate recorded files independently below.
    if !(status.success() || requested && status.code() == Some(1)) {
        return Err(format!("Media client exited with {status}: {detail}"));
    }
    if !recording {
        return Ok(launched.elapsed().as_millis() as u64);
    }
    let (pos, bytes) = wav_data(file).ok_or("Could not read the finalized WAV header")?;
    if bytes == 0
        || !bytes.is_multiple_of(4)
        || file.metadata().map_err(|e| e.to_string())?.len() != pos + u64::from(bytes)
    {
        return Err("The WAV file is incomplete; check available disk space".into());
    }
    file.sync_data()
        .map_err(|e| format!("Could not save WAV: {e}"))?;
    Ok(u64::from(bytes) / BYTES_PER_MS)
}

fn wav_data(file: &File) -> Option<(u64, u32)> {
    let mut header = [0; 12];
    file.read_exact_at(&mut header, 0).ok()?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return None;
    }
    let mut pos = 12;
    while pos < 65536 {
        let mut chunk = [0; 8];
        file.read_exact_at(&mut chunk, pos).ok()?;
        let len = u32::from_le_bytes(chunk[4..].try_into().ok()?);
        if &chunk[..4] == b"data" {
            return Some((pos + 8, len));
        }
        pos += 8 + u64::from(len) + u64::from(len % 2);
    }
    None
}

fn finish_child(child: &mut Child) -> io::Result<(ExitStatus, bool)> {
    if let Some(status) = child.try_wait()? {
        return Ok((status, false));
    }
    unsafe {
        let pid = child.id() as libc::pid_t;
        libc::kill(pid, libc::SIGTERM);
        // A paused encoder also needs to run its termination handler to seal the WAV.
        libc::kill(pid, libc::SIGCONT);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Ok((status, true));
        }
        thread::sleep(POLL);
    }
    child.kill()?;
    child.wait().map(|status| (status, false))
}
