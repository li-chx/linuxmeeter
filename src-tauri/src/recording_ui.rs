//! Native audio and directory pickers. Recording itself never opens a dialog.
use crate::recorder::{Recorder, RecorderStatus};
use crate::AppData;
use gtk::{glib, prelude::*};
use lm_engine::persist;
use lm_protocol::{BusId, MediaKind};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, WebviewWindow};

fn default_directory() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Music)
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(glib::home_dir)
}

fn recording_directory() -> Result<PathBuf, String> {
    persist::load_recording_directory()
        .map(|dir| dir.unwrap_or_else(default_directory))
        .map_err(|e| format!("Cannot read recording folder settings ({e})"))
}

fn directory_path(input: &Path) -> Result<PathBuf, String> {
    let directory = match input.strip_prefix("~") {
        Ok(relative) => glib::home_dir().join(relative),
        Err(_) => input.to_path_buf(),
    };
    if !directory.is_absolute() {
        return Err("Enter an absolute folder path or a path starting with ~/".into());
    }
    if !directory.is_dir() {
        return Err(format!(
            "Recording folder unavailable ({})",
            directory.display()
        ));
    }
    Ok(directory)
}

fn path_string(path: PathBuf) -> Result<String, String> {
    path.into_os_string()
        .into_string()
        .map_err(|_| "Choose a folder with a UTF-8 path".into())
}

fn recording_path(directory: &Path) -> Result<PathBuf, String> {
    let now = glib::DateTime::now_local().map_err(|e| e.to_string())?;
    let stamp = now.format("%Y%m%d-%H%M%S").map_err(|e| e.to_string())?;
    let millis = now.microsecond() / 1000;
    // The transport opens the WAV with create_new, even on a clock collision.
    Ok(directory_path(directory)?.join(format!("LM-{stamp}-{millis:03}.wav")))
}

async fn choose_file(
    window: WebviewWindow,
    action: gtk::FileChooserAction,
    directory: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    let parent = window.gtk_window().map_err(|e| e.to_string())?;
    let folder = action == gtk::FileChooserAction::SelectFolder;
    let chooser = gtk::FileChooserNative::new(
        Some(if folder {
            "Recording folder"
        } else {
            "Open audio file"
        }),
        Some(&parent),
        action,
        Some(if folder { "Select" } else { "Open" }),
        Some("Cancel"),
    );
    chooser.set_modal(true);
    chooser.set_local_only(true);
    chooser.set_current_folder(
        directory
            .filter(|p| p.is_dir())
            .unwrap_or_else(default_directory),
    );
    if !folder {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Audio files"));
        filter.add_mime_type("audio/*");
        for ext in [
            "wav", "wave", "flac", "ogg", "oga", "opus", "aiff", "aif", "mp3", "au", "caf",
        ] {
            filter.add_pattern(&format!("*.{ext}"));
            filter.add_pattern(&format!("*.{}", ext.to_uppercase()));
        }
        chooser.add_filter(filter);
        let all = gtk::FileFilter::new();
        all.set_name(Some("All files"));
        all.add_pattern("*");
        chooser.add_filter(all);
    }
    let response = chooser.run_future().await;
    let path = chooser.filename();
    chooser.destroy();
    if response != gtk::ResponseType::Accept {
        return Ok(None);
    }
    path.map(Some).ok_or_else(|| "Choose a local path".into())
}

async fn pick(
    window: WebviewWindow,
    action: gtk::FileChooserAction,
    directory: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    let app = window.app_handle().clone();
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    app.run_on_main_thread(move || {
        glib::MainContext::default().spawn_local(async move {
            let _ = tx.send(choose_file(window, action, directory).await).await;
        });
    })
    .map_err(|e| e.to_string())?;
    rx.recv().await.ok_or("File chooser closed unexpectedly")?
}

#[tauri::command]
pub async fn get_recording_directory() -> Result<String, String> {
    path_string(recording_directory()?)
}

#[tauri::command]
pub async fn set_recording_directory(directory: String) -> Result<String, String> {
    let path = directory_path(Path::new(&directory))?;
    let path = path_string(path)?;
    persist::save_recording_directory(Path::new(&path))
        .map_err(|e| format!("Cannot save recording folder settings ({e})"))?;
    Ok(path)
}

#[tauri::command]
pub async fn choose_recording_directory(window: WebviewWindow) -> Result<Option<String>, String> {
    pick(
        window,
        gtk::FileChooserAction::SelectFolder,
        recording_directory().ok(),
    )
    .await?
    .map(path_string)
    .transpose()
}

async fn with_recorder(
    app: AppHandle,
    op: impl FnOnce(&Recorder) -> Result<RecorderStatus, String> + Send + 'static,
) -> Result<RecorderStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = op(&app.state::<Recorder>())?;
        if let Some(item) = app.try_state::<tauri::menu::MenuItem<tauri::Wry>>() {
            let text = match (s.recording, s.playing) {
                (true, true) => "Show mixer (recording and playing)",
                (true, false) => "Show mixer (recording)",
                (false, true) => "Show mixer (playing)",
                _ => "Show mixer",
            };
            if item.text().ok().as_deref() != Some(text) {
                let _ = item.set_text(text);
            }
        }
        Ok(s)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn start_recording(app: AppHandle, buses: Vec<BusId>) -> Result<RecorderStatus, String> {
    let path = recording_path(&recording_directory()?)?;
    let engine = app.state::<AppData>().cmd_tx.clone();
    with_recorder(app, move |r| r.record(engine, buses, path)).await
}

#[tauri::command]
pub async fn open_playback_file(window: WebviewWindow) -> Result<Option<RecorderStatus>, String> {
    let app = window.app_handle().clone();
    let previous = with_recorder(app.clone(), Recorder::status).await?;
    if previous.playing {
        return Err("Stop playback before loading another file".into());
    }
    let directory = previous
        .playback_path
        .or(previous.last_recording_path)
        .and_then(|path| path.parent().map(PathBuf::from))
        .or_else(|| recording_directory().ok());
    let Some(path) = pick(window, gtk::FileChooserAction::Open, directory).await? else {
        return Ok(None);
    };
    with_recorder(app, move |r| r.load(Some(path)))
        .await
        .map(Some)
}

#[tauri::command]
pub async fn use_last_recording(app: AppHandle) -> Result<RecorderStatus, String> {
    with_recorder(app, |r| r.load(None)).await
}

#[tauri::command]
pub async fn start_playback(app: AppHandle, buses: Vec<BusId>) -> Result<RecorderStatus, String> {
    let engine = app.state::<AppData>().cmd_tx.clone();
    with_recorder(app, move |r| r.play(engine, buses)).await
}

#[tauri::command]
pub async fn stop_recording(app: AppHandle) -> Result<RecorderStatus, String> {
    with_recorder(app, |r| r.stop(MediaKind::Record)).await
}

#[tauri::command]
pub async fn stop_playback(app: AppHandle) -> Result<RecorderStatus, String> {
    with_recorder(app, |r| r.stop(MediaKind::Playback)).await
}

#[tauri::command]
pub async fn set_media_routes(app: AppHandle, buses: Vec<BusId>) -> Result<RecorderStatus, String> {
    with_recorder(app, move |r| r.routes(buses)).await
}

#[tauri::command]
pub async fn recorder_status(app: AppHandle) -> Result<RecorderStatus, String> {
    with_recorder(app, Recorder::status).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_uses_unique_names_inside_the_selected_directory() {
        let dir = std::env::temp_dir();
        let first = recording_path(&dir).unwrap();
        assert_eq!(first.parent(), Some(dir.as_path()));
        assert!(first
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("LM-"));
        assert_eq!(first.extension().unwrap(), "wav");
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_ne!(recording_path(&dir).unwrap(), first);
    }

    #[test]
    fn invalid_paths_cannot_silently_redirect_a_take() {
        assert!(directory_path(Path::new("")).is_err());
        assert!(directory_path(Path::new("relative/folder")).is_err());
        assert!(directory_path(Path::new("/dev/null")).is_err());
        assert!(directory_path(Path::new("/dev/null/not-a-folder")).is_err());
        if glib::home_dir().is_dir() {
            assert_eq!(directory_path(Path::new("~/")).unwrap(), glib::home_dir());
        }
    }
}
