//! Playback and recording on the same selected mixer buses.
mod transport;

use lm_protocol::{BusId, MediaKind};
use serde::Serialize;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use transport::{EngineSender, Run};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderStatus {
    pub recording: bool,
    pub buses: Vec<BusId>,
    pub path: Option<PathBuf>,
    pub elapsed_ms: u64,
    pub error: Option<String>,
    pub last_recording_path: Option<PathBuf>,
    pub playing: bool,
    pub playback_path: Option<PathBuf>,
    pub playback_elapsed_ms: u64,
    pub playback_error: Option<String>,
}

#[derive(Default)]
pub struct Recorder(Mutex<State>);

#[derive(Default)]
struct State {
    recording: Deck,
    playback: Deck,
    buses: Vec<BusId>,
    last_recording: Option<PathBuf>,
}

#[derive(Default)]
struct Deck {
    run: Option<Run>,
    path: Option<PathBuf>,
    elapsed: u64,
    error: Option<String>,
}

impl Deck {
    fn start(
        &mut self,
        kind: MediaKind,
        engine: EngineSender,
        path: PathBuf,
        buses: Vec<BusId>,
    ) -> Result<(), String> {
        if self.run.is_some() {
            return Err("This transport is already running".into());
        }
        self.run = Some(Run::start(kind, engine, path.clone(), buses)?);
        self.path = Some(path);
        self.elapsed = 0;
        self.error = None;
        Ok(())
    }

    fn finish(&mut self) -> bool {
        let Some(run) = self.run.take() else {
            return false;
        };
        self.elapsed = run.elapsed_ms();
        match run.finish() {
            Ok(elapsed) => {
                self.elapsed = elapsed;
                true
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    fn elapsed_ms(&self) -> u64 {
        self.run
            .as_ref()
            .map(Run::elapsed_ms)
            .unwrap_or(self.elapsed)
    }
}

fn selection(mut buses: Vec<BusId>) -> Vec<BusId> {
    buses.sort_unstable();
    buses.dedup();
    buses
}

impl State {
    fn deck(&mut self, kind: MediaKind) -> &mut Deck {
        match kind {
            MediaKind::Record => &mut self.recording,
            MediaKind::Playback => &mut self.playback,
        }
    }

    fn start(
        &mut self,
        kind: MediaKind,
        engine: EngineSender,
        path: PathBuf,
        requested: Vec<BusId>,
    ) -> Result<(), String> {
        // Starting the other transport inherits the live selection, including silence.
        let buses = if self.recording.run.is_some() || self.playback.run.is_some() {
            self.buses.clone()
        } else {
            selection(requested)
        };
        self.deck(kind).start(kind, engine, path, buses.clone())?;
        self.buses = buses;
        Ok(())
    }

    fn finish(&mut self, kind: MediaKind) {
        if self.deck(kind).finish() && kind == MediaKind::Record {
            self.last_recording.clone_from(&self.recording.path);
        }
    }

    fn status(&self) -> RecorderStatus {
        RecorderStatus {
            recording: self.recording.run.is_some(),
            buses: self.buses.clone(),
            path: self.recording.path.clone(),
            elapsed_ms: self.recording.elapsed_ms(),
            error: self.recording.error.clone(),
            last_recording_path: self.last_recording.clone(),
            playing: self.playback.run.is_some(),
            playback_path: self.playback.path.clone(),
            playback_elapsed_ms: self.playback.elapsed_ms(),
            playback_error: self.playback.error.clone(),
        }
    }

    fn check_input(&self, path: &Path) -> Result<(), String> {
        let info = path
            .metadata()
            .map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
        if !path.is_absolute() || !info.is_file() {
            return Err("Choose a local audio file".into());
        }
        if self.recording.run.is_some() {
            if let Some(active) = self
                .recording
                .path
                .as_ref()
                .and_then(|p| fs::metadata(p).ok())
            {
                if (active.dev(), active.ino()) == (info.dev(), info.ino()) {
                    return Err("Finish the recording before playing its file".into());
                }
            }
        }
        Ok(())
    }
}

impl Recorder {
    fn state(&self) -> MutexGuard<'_, State> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for kind in [MediaKind::Record, MediaKind::Playback] {
            if s.deck(kind).run.as_ref().is_some_and(Run::finished) {
                s.finish(kind);
            }
        }
        s
    }

    pub fn record(
        &self,
        engine: EngineSender,
        buses: Vec<BusId>,
        path: PathBuf,
    ) -> Result<RecorderStatus, String> {
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("wav"))
        {
            return Err("Choose an absolute path with a .wav extension".into());
        }
        let mut s = self.state();
        s.start(MediaKind::Record, engine, path, buses)?;
        Ok(s.status())
    }

    pub fn load(&self, path: Option<PathBuf>) -> Result<RecorderStatus, String> {
        let mut s = self.state();
        if s.playback.run.is_some() {
            return Err("Stop playback before loading another file".into());
        }
        let path = path
            .or_else(|| s.last_recording.clone())
            .ok_or("No finished recording is available")?;
        s.check_input(&path)?;
        s.playback.path = Some(path);
        s.playback.elapsed = 0;
        s.playback.error = None;
        Ok(s.status())
    }

    pub fn play(&self, engine: EngineSender, buses: Vec<BusId>) -> Result<RecorderStatus, String> {
        let mut s = self.state();
        let path = s
            .playback
            .path
            .clone()
            .ok_or("Choose an audio file to play")?;
        s.check_input(&path)?;
        s.start(MediaKind::Playback, engine, path, buses)?;
        Ok(s.status())
    }

    pub fn stop(&self, kind: MediaKind) -> Result<RecorderStatus, String> {
        let mut s = self.state();
        s.finish(kind);
        Ok(s.status())
    }

    pub fn routes(&self, buses: Vec<BusId>) -> Result<RecorderStatus, String> {
        let mut s = self.state();
        let buses = selection(buses);
        let active = [s.recording.run.as_ref(), s.playback.run.as_ref()];
        Run::set_shared_routes(active, &buses)?;
        s.buses = buses;
        Ok(s.status())
    }

    pub fn status(&self) -> Result<RecorderStatus, String> {
        Ok(self.state().status())
    }

    pub fn shutdown(&self) {
        let mut s = self.state();
        s.finish(MediaKind::Playback);
        s.finish(MediaKind::Record);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests;
