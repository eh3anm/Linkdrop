use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use linkdrop_core::{
    default_download_dir, DownloadEngine, DownloadProgress, DownloadRequest, EngineManager,
    EngineStatus, LinkDropError, MediaMetadata, MockEngine, MockEngineConfig, QualityPreset,
    QueueManager, Result as CoreResult, TaskSnapshot, UpdateOutcome, YtDlpEngine,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Lazy-bootstrapping wrapper around [`YtDlpEngine`] so the desktop window opens instantaneously
/// while automatically downloading `yt-dlp` on first use if missing.
struct LazyYtDlpEngine {
    manager: EngineManager,
    inner: Mutex<Option<YtDlpEngine>>,
}

impl LazyYtDlpEngine {
    fn new(manager: EngineManager) -> Self {
        let initial = YtDlpEngine::from_manager(&manager).ok();
        Self {
            manager,
            inner: Mutex::new(initial),
        }
    }

    async fn resolve(&self) -> CoreResult<YtDlpEngine> {
        let mut guard = self.inner.lock().await;
        if let Some(engine) = guard.as_ref() {
            if engine.yt_dlp_path().is_file() {
                return Ok(engine.clone());
            }
        }
        let bootstrapped = YtDlpEngine::auto_bootstrap(&self.manager).await?;
        *guard = Some(bootstrapped.clone());
        Ok(bootstrapped)
    }

    async fn refresh(&self) {
        let mut guard = self.inner.lock().await;
        *guard = YtDlpEngine::from_manager(&self.manager).ok();
    }
}

#[async_trait]
impl DownloadEngine for LazyYtDlpEngine {
    async fn fetch_metadata(&self, url: &str) -> CoreResult<MediaMetadata> {
        let engine = self.resolve().await?;
        engine.fetch_metadata(url).await
    }

    async fn download(
        &self,
        task_id: Uuid,
        request: &DownloadRequest,
        progress_tx: mpsc::Sender<DownloadProgress>,
        cancel_token: CancellationToken,
    ) -> CoreResult<PathBuf> {
        let engine = self.resolve().await?;
        engine
            .download(task_id, request, progress_tx, cancel_token)
            .await
    }

    async fn version(&self) -> CoreResult<String> {
        let engine = self.resolve().await?;
        engine.version().await
    }
}

struct AppState {
    queue: QueueManager,
    engine_manager: EngineManager,
    lazy_engine: Option<Arc<LazyYtDlpEngine>>,
    output_dir: RwLock<PathBuf>,
    mock_mode: bool,
}

#[derive(Debug, Serialize)]
struct AppInfo {
    version: String,
    output_dir: String,
    engine_status: EngineStatus,
    mock_mode: bool,
}

#[tauri::command]
async fn get_app_info(state: State<'_, AppState>) -> Result<AppInfo, String> {
    let output_dir = state.output_dir.read().await.to_string_lossy().to_string();
    let engine_status = state.engine_manager.status().await;
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        output_dir,
        engine_status,
        mock_mode: state.mock_mode,
    })
}

#[tauri::command]
async fn set_output_dir(path: String, state: State<'_, AppState>) -> Result<String, String> {
    let pb = PathBuf::from(path.trim());
    if pb.as_os_str().is_empty() {
        return Err("Output directory cannot be empty".into());
    }
    tokio::fs::create_dir_all(&pb)
        .await
        .map_err(|e| format!("Failed to create directory: {e}"))?;
    let normalized = pb.to_string_lossy().to_string();
    *state.output_dir.write().await = pb;
    Ok(normalized)
}

#[tauri::command]
async fn list_tasks(state: State<'_, AppState>) -> Result<Vec<TaskSnapshot>, String> {
    Ok(state.queue.list_tasks().await)
}

#[tauri::command]
async fn enqueue_text(
    text: String,
    quality: QualityPreset,
    output_dir: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<TaskSnapshot>, String> {
    let target_dir = match output_dir {
        Some(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => state.output_dir.read().await.clone(),
    };
    state
        .queue
        .enqueue_from_text(&text, quality, target_dir)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn enqueue_txt_file(
    path: String,
    quality: QualityPreset,
    output_dir: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<TaskSnapshot>, String> {
    let content = tokio::fs::read_to_string(&path)
        .await
        .map_err(|e| format!("Failed to read '{}': {e}", path))?;
    let target_dir = match output_dir {
        Some(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => state.output_dir.read().await.clone(),
    };
    state
        .queue
        .enqueue_from_text(&content, quality, target_dir)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pause_task(task_id: Uuid, state: State<'_, AppState>) -> Result<(), String> {
    state.queue.pause(task_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn resume_task(task_id: Uuid, state: State<'_, AppState>) -> Result<(), String> {
    state.queue.resume(task_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn cancel_task(task_id: Uuid, state: State<'_, AppState>) -> Result<(), String> {
    state.queue.cancel(task_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn remove_task(task_id: Uuid, state: State<'_, AppState>) -> Result<(), String> {
    state.queue.remove(task_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn clear_finished(state: State<'_, AppState>) -> Result<Vec<Uuid>, String> {
    Ok(state.queue.clear_finished().await)
}

#[tauri::command]
async fn update_engine(state: State<'_, AppState>) -> Result<UpdateOutcome, String> {
    if state.mock_mode {
        return Ok(UpdateOutcome {
            binary_path: PathBuf::from("mock://yt-dlp"),
            previous_version: Some("mock".into()),
            current_version: Some("mock".into()),
            downloaded_bytes: 0,
            message: "Mock mode active — no update required.".into(),
        });
    }

    let outcome = state
        .engine_manager
        .update_yt_dlp()
        .await
        .map_err(|e| e.to_string())?;
    if let Some(lazy) = &state.lazy_engine {
        lazy.refresh().await;
    }
    Ok(outcome)
}

#[tauri::command]
async fn open_output_folder(
    path: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let target = match path {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => state.output_dir.read().await.clone(),
    };

    if target.is_file() {
        app.opener()
            .reveal_item_in_dir(&target)
            .map_err(|e| e.to_string())
    } else {
        let dir = if target.is_dir() {
            target
        } else {
            target
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(default_download_dir)
        };
        app.opener()
            .open_path(dir.to_string_lossy().to_string(), None::<&str>)
            .map_err(|e| e.to_string())
    }
}

fn build_app_state() -> std::result::Result<AppState, LinkDropError> {
    let mock_mode = std::env::var("LINKDROP_MOCK")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let engine_manager = EngineManager::new()?;
    let (engine, lazy_engine): (Arc<dyn DownloadEngine>, Option<Arc<LazyYtDlpEngine>>) =
        if mock_mode {
            let mock = Arc::new(MockEngine::new(MockEngineConfig {
                steps: 25,
                step_delay: Duration::from_millis(120),
                total_bytes: 18 * 1024 * 1024,
                create_output_file: true,
            }));
            (mock, None)
        } else {
            let lazy = Arc::new(LazyYtDlpEngine::new(engine_manager.clone()));
            (lazy.clone(), Some(lazy))
        };

    let queue = QueueManager::new(engine, 3);
    Ok(AppState {
        queue,
        engine_manager,
        lazy_engine,
        output_dir: RwLock::new(default_download_dir()),
        mock_mode,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let state = build_app_state().expect("failed to initialize LinkDrop state");
    let queue_for_events = state.queue.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let mut rx = queue_for_events.subscribe();

            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(event) => {
                            let _ = app_handle.emit("linkdrop://queue-event", &event);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title("LinkDrop");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            set_output_dir,
            list_tasks,
            enqueue_text,
            enqueue_txt_file,
            pause_task,
            resume_task,
            cancel_task,
            remove_task,
            clear_finished,
            update_engine,
            open_output_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running LinkDrop desktop application");
}
