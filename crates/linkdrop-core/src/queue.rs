use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::Utc;
use tokio::sync::{broadcast, mpsc, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::engine::DownloadEngine;
use crate::error::{LinkDropError, Result};
use crate::model::{
    DownloadProgress, DownloadRequest, DownloadStatus, QualityPreset, QueueEvent, TaskSnapshot,
};
use crate::url_utils::{extract_urls_from_text, validate_url};

const EVENT_CHANNEL_CAPACITY: usize = 512;

struct ManagedTask {
    snapshot: TaskSnapshot,
    cancel_token: CancellationToken,
    pause_requested: Arc<AtomicBool>,
}

/// Concurrent async download queue manager backed by any [`DownloadEngine`].
#[derive(Clone)]
pub struct QueueManager {
    engine: Arc<dyn DownloadEngine>,
    semaphore: Arc<Semaphore>,
    tasks: Arc<RwLock<HashMap<Uuid, ManagedTask>>>,
    order: Arc<RwLock<Vec<Uuid>>>,
    events_tx: broadcast::Sender<QueueEvent>,
    max_concurrent: usize,
}

impl QueueManager {
    /// Creates a new [`QueueManager`] with the given engine and maximum concurrent downloads.
    pub fn new(engine: Arc<dyn DownloadEngine>, max_concurrent: usize) -> Self {
        let concurrency = max_concurrent.max(1);
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            engine,
            semaphore: Arc::new(Semaphore::new(concurrency)),
            tasks: Arc::new(RwLock::new(HashMap::new())),
            order: Arc::new(RwLock::new(Vec::new())),
            events_tx,
            max_concurrent: concurrency,
        }
    }

    /// Returns the configured concurrency limit.
    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    /// Returns a reference to the underlying [`DownloadEngine`].
    pub fn engine(&self) -> Arc<dyn DownloadEngine> {
        Arc::clone(&self.engine)
    }

    /// Subscribes to live [`QueueEvent`] notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<QueueEvent> {
        self.events_tx.subscribe()
    }

    /// Enqueues a single download request and immediately schedules it onto the async pool.
    pub async fn enqueue(&self, mut request: DownloadRequest) -> Result<TaskSnapshot> {
        request.url = validate_url(&request.url)?;

        let id = Uuid::new_v4();
        let now = Utc::now();
        let snapshot = TaskSnapshot {
            id,
            request,
            metadata: None,
            progress: DownloadProgress::queued(id),
            output_path: None,
            created_at: now,
            updated_at: now,
        };

        let cancel_token = CancellationToken::new();
        let pause_requested = Arc::new(AtomicBool::new(false));

        {
            let mut tasks = self.tasks.write().await;
            tasks.insert(
                id,
                ManagedTask {
                    snapshot: snapshot.clone(),
                    cancel_token: cancel_token.clone(),
                    pause_requested: Arc::clone(&pause_requested),
                },
            );
        }
        {
            let mut order = self.order.write().await;
            order.push(id);
        }

        self.emit(QueueEvent::TaskAdded {
            task: Box::new(snapshot.clone()),
        });

        self.spawn_worker(id, cancel_token, pause_requested);
        Ok(snapshot)
    }

    /// Extracts valid URLs from arbitrary text (e.g., pasted multi-line text or `.txt` file)
    /// and enqueues all of them using the provided quality preset and output directory.
    pub async fn enqueue_from_text(
        &self,
        text: &str,
        quality: QualityPreset,
        output_dir: PathBuf,
    ) -> Result<Vec<TaskSnapshot>> {
        let urls = extract_urls_from_text(text);
        if urls.is_empty() {
            return Err(LinkDropError::InvalidUrl(
                "no valid http(s) URLs found in input".into(),
            ));
        }

        let mut added = Vec::with_capacity(urls.len());
        for url in urls {
            let req = DownloadRequest::new(url, quality, output_dir.clone());
            added.push(self.enqueue(req).await?);
        }
        Ok(added)
    }

    /// Returns all tasks in insertion order (newest last).
    pub async fn list_tasks(&self) -> Vec<TaskSnapshot> {
        let order = self.order.read().await;
        let tasks = self.tasks.read().await;
        order
            .iter()
            .filter_map(|id| tasks.get(id).map(|t| t.snapshot.clone()))
            .collect()
    }

    /// Looks up a single task snapshot by ID.
    pub async fn get_task(&self, task_id: Uuid) -> Option<TaskSnapshot> {
        self.tasks
            .read()
            .await
            .get(&task_id)
            .map(|t| t.snapshot.clone())
    }

    /// Cancels a queued, active, or paused download task.
    pub async fn cancel(&self, task_id: Uuid) -> Result<()> {
        let mut tasks = self.tasks.write().await;
        let task = tasks
            .get_mut(&task_id)
            .ok_or(LinkDropError::TaskNotFound(task_id))?;

        if task.snapshot.progress.status.is_terminal() {
            return Ok(());
        }

        task.pause_requested.store(false, Ordering::SeqCst);
        let was_paused = matches!(task.snapshot.progress.status, DownloadStatus::Paused);
        task.cancel_token.cancel();

        task.snapshot.progress.status = DownloadStatus::Cancelled;
        task.snapshot.updated_at = Utc::now();
        drop(tasks);

        if was_paused {
            self.emit(QueueEvent::TaskStatusChanged {
                task_id,
                status: DownloadStatus::Cancelled,
            });
            self.emit(QueueEvent::TaskCancelled { task_id });
        }
        Ok(())
    }

    /// Pauses a queued or active download task so it can be resumed later.
    pub async fn pause(&self, task_id: Uuid) -> Result<()> {
        let mut tasks = self.tasks.write().await;
        let task = tasks
            .get_mut(&task_id)
            .ok_or(LinkDropError::TaskNotFound(task_id))?;

        if matches!(task.snapshot.progress.status, DownloadStatus::Paused) {
            return Ok(());
        }
        if task.snapshot.progress.status.is_terminal() {
            return Err(LinkDropError::InvalidState {
                task_id,
                reason: format!(
                    "cannot pause task in state {}",
                    task.snapshot.progress.status
                ),
            });
        }

        task.pause_requested.store(true, Ordering::SeqCst);
        task.cancel_token.cancel();
        task.snapshot.progress.status = DownloadStatus::Paused;
        task.snapshot.progress.speed_bytes_per_sec = None;
        task.snapshot.progress.speed_text = None;
        task.snapshot.progress.eta_secs = None;
        task.snapshot.progress.eta_text = None;
        task.snapshot.updated_at = Utc::now();
        drop(tasks);

        self.emit(QueueEvent::TaskStatusChanged {
            task_id,
            status: DownloadStatus::Paused,
        });
        Ok(())
    }

    /// Resumes a paused, failed, or cancelled task with a fresh cancellation token.
    pub async fn resume(&self, task_id: Uuid) -> Result<()> {
        let (cancel_token, pause_requested) = {
            let mut tasks = self.tasks.write().await;
            let task = tasks
                .get_mut(&task_id)
                .ok_or(LinkDropError::TaskNotFound(task_id))?;

            match task.snapshot.progress.status {
                DownloadStatus::Paused | DownloadStatus::Failed(_) | DownloadStatus::Cancelled => {}
                ref other => {
                    return Err(LinkDropError::InvalidState {
                        task_id,
                        reason: format!("cannot resume task in state {other}"),
                    });
                }
            }

            let new_token = CancellationToken::new();
            let new_pause = Arc::new(AtomicBool::new(false));
            task.cancel_token = new_token.clone();
            task.pause_requested = Arc::clone(&new_pause);
            task.snapshot.progress.status = DownloadStatus::Queued;
            task.snapshot.updated_at = Utc::now();
            (new_token, new_pause)
        };

        self.emit(QueueEvent::TaskStatusChanged {
            task_id,
            status: DownloadStatus::Queued,
        });
        self.spawn_worker(task_id, cancel_token, pause_requested);
        Ok(())
    }

    /// Removes a task from the queue (cancelling it first if still running).
    pub async fn remove(&self, task_id: Uuid) -> Result<()> {
        {
            let mut tasks = self.tasks.write().await;
            let task = tasks
                .remove(&task_id)
                .ok_or(LinkDropError::TaskNotFound(task_id))?;
            task.pause_requested.store(false, Ordering::SeqCst);
            task.cancel_token.cancel();
        }
        {
            let mut order = self.order.write().await;
            order.retain(|id| *id != task_id);
        }
        self.emit(QueueEvent::TaskRemoved { task_id });
        Ok(())
    }

    /// Removes all completed, failed, or cancelled tasks from the queue.
    pub async fn clear_finished(&self) -> Vec<Uuid> {
        let finished_ids: Vec<Uuid> = {
            let tasks = self.tasks.read().await;
            tasks
                .iter()
                .filter(|(_, t)| t.snapshot.progress.status.is_terminal())
                .map(|(id, _)| *id)
                .collect()
        };

        if !finished_ids.is_empty() {
            let mut tasks = self.tasks.write().await;
            for id in &finished_ids {
                tasks.remove(id);
            }
            let mut order = self.order.write().await;
            order.retain(|id| !finished_ids.contains(id));
            drop(order);
            drop(tasks);

            for id in &finished_ids {
                self.emit(QueueEvent::TaskRemoved { task_id: *id });
            }
        }
        finished_ids
    }

    fn emit(&self, event: QueueEvent) {
        let _ = self.events_tx.send(event);
    }

    fn spawn_worker(
        &self,
        task_id: Uuid,
        cancel_token: CancellationToken,
        pause_requested: Arc<AtomicBool>,
    ) {
        let manager = self.clone();

        tokio::spawn(async move {
            // Acquire a concurrency slot while respecting cancellation/pause.
            let _permit = tokio::select! {
                _ = cancel_token.cancelled() => {
                    manager.handle_interruption(task_id, &pause_requested).await;
                    return;
                }
                permit = manager.semaphore.clone().acquire_owned() => {
                    match permit {
                        Ok(p) => p,
                        Err(_) => return,
                    }
                }
            };

            let request = {
                let tasks = manager.tasks.read().await;
                match tasks.get(&task_id) {
                    Some(t) => t.snapshot.request.clone(),
                    None => return,
                }
            };

            // 1. Metadata phase (best-effort if not already fetched).
            let has_metadata = {
                let tasks = manager.tasks.read().await;
                tasks
                    .get(&task_id)
                    .map(|t| t.snapshot.metadata.is_some())
                    .unwrap_or(false)
            };

            if !has_metadata {
                manager
                    .set_status(task_id, DownloadStatus::FetchingMetadata)
                    .await;

                let meta_result = tokio::select! {
                    _ = cancel_token.cancelled() => {
                        manager.handle_interruption(task_id, &pause_requested).await;
                        return;
                    }
                    res = manager.engine.fetch_metadata(&request.url) => res,
                };

                match meta_result {
                    Ok(metadata) => {
                        {
                            let mut tasks = manager.tasks.write().await;
                            if let Some(t) = tasks.get_mut(&task_id) {
                                t.snapshot.metadata = Some(metadata.clone());
                                t.snapshot.updated_at = Utc::now();
                            }
                        }
                        manager.emit(QueueEvent::MetadataFetched { task_id, metadata });
                    }
                    Err(err) => {
                        // Metadata fetch failure shouldn't hide cancellation; otherwise fail gracefully.
                        if cancel_token.is_cancelled() {
                            manager.handle_interruption(task_id, &pause_requested).await;
                            return;
                        }
                        warn!("Metadata fetch failed for {task_id}: {err}");
                        manager.mark_failed(task_id, err.to_string()).await;
                        return;
                    }
                }
            }

            // 2. Download phase with live progress forwarding.
            manager
                .set_status(task_id, DownloadStatus::Downloading)
                .await;

            let (progress_tx, mut progress_rx) = mpsc::channel::<DownloadProgress>(64);
            let progress_manager = manager.clone();
            let progress_forwarder = tokio::spawn(async move {
                while let Some(progress) = progress_rx.recv().await {
                    {
                        let mut tasks = progress_manager.tasks.write().await;
                        if let Some(t) = tasks.get_mut(&task_id) {
                            // Do not overwrite paused/cancelled status with late progress ticks.
                            if matches!(
                                t.snapshot.progress.status,
                                DownloadStatus::Paused | DownloadStatus::Cancelled
                            ) {
                                continue;
                            }
                            t.snapshot.progress = progress.clone();
                            t.snapshot.updated_at = Utc::now();
                        }
                    }
                    progress_manager.emit(QueueEvent::ProgressUpdated { progress });
                }
            });

            let result = manager
                .engine
                .download(task_id, &request, progress_tx, cancel_token.clone())
                .await;

            let _ = progress_forwarder.await;

            match result {
                Ok(output_path) => {
                    {
                        let mut tasks = manager.tasks.write().await;
                        if let Some(t) = tasks.get_mut(&task_id) {
                            t.snapshot.output_path = Some(output_path.clone());
                            t.snapshot.progress.percent = 100.0;
                            t.snapshot.progress.status = DownloadStatus::Completed;
                            t.snapshot.progress.speed_bytes_per_sec = None;
                            t.snapshot.progress.speed_text = None;
                            t.snapshot.progress.eta_secs = Some(0);
                            t.snapshot.progress.eta_text = Some("00:00".to_string());
                            t.snapshot.updated_at = Utc::now();
                        }
                    }
                    manager.emit(QueueEvent::TaskStatusChanged {
                        task_id,
                        status: DownloadStatus::Completed,
                    });
                    manager.emit(QueueEvent::TaskCompleted {
                        task_id,
                        output_path,
                    });
                }
                Err(LinkDropError::Cancelled(_)) => {
                    manager.handle_interruption(task_id, &pause_requested).await;
                }
                Err(err) => {
                    if cancel_token.is_cancelled() {
                        manager.handle_interruption(task_id, &pause_requested).await;
                    } else {
                        debug!("Download failed for {task_id}: {err}");
                        manager.mark_failed(task_id, err.to_string()).await;
                    }
                }
            }
        });
    }

    async fn set_status(&self, task_id: Uuid, status: DownloadStatus) {
        {
            let mut tasks = self.tasks.write().await;
            if let Some(t) = tasks.get_mut(&task_id) {
                t.snapshot.progress.status = status.clone();
                t.snapshot.updated_at = Utc::now();
            }
        }
        self.emit(QueueEvent::TaskStatusChanged { task_id, status });
    }

    async fn mark_failed(&self, task_id: Uuid, error: String) {
        let status = DownloadStatus::Failed(error.clone());
        {
            let mut tasks = self.tasks.write().await;
            if let Some(t) = tasks.get_mut(&task_id) {
                t.snapshot.progress.status = status.clone();
                t.snapshot.progress.speed_bytes_per_sec = None;
                t.snapshot.progress.speed_text = None;
                t.snapshot.updated_at = Utc::now();
            }
        }
        self.emit(QueueEvent::TaskStatusChanged { task_id, status });
        self.emit(QueueEvent::TaskFailed { task_id, error });
    }

    async fn handle_interruption(&self, task_id: Uuid, pause_requested: &AtomicBool) {
        if pause_requested.load(Ordering::SeqCst) {
            let mut tasks = self.tasks.write().await;
            if let Some(t) = tasks.get_mut(&task_id) {
                t.snapshot.progress.status = DownloadStatus::Paused;
                t.snapshot.updated_at = Utc::now();
            }
        } else {
            {
                let mut tasks = self.tasks.write().await;
                if let Some(t) = tasks.get_mut(&task_id) {
                    t.snapshot.progress.status = DownloadStatus::Cancelled;
                    t.snapshot.updated_at = Utc::now();
                }
            }
            self.emit(QueueEvent::TaskStatusChanged {
                task_id,
                status: DownloadStatus::Cancelled,
            });
            self.emit(QueueEvent::TaskCancelled { task_id });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::mock::{MockEngine, MockEngineConfig};

    #[tokio::test]
    async fn queue_executes_concurrent_downloads_and_emits_events() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(MockEngine::new(MockEngineConfig {
            steps: 3,
            step_delay: Duration::from_millis(10),
            total_bytes: 3000,
            create_output_file: true,
        }));
        let queue = QueueManager::new(engine, 2);
        let mut rx = queue.subscribe();

        let added = queue
            .enqueue_from_text(
                "https://example.com/v/1\nhttps://example.com/v/2\nhttps://example.com/v/3",
                QualityPreset::Video1080p,
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();
        assert_eq!(added.len(), 3);

        let mut completed = 0usize;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while completed < 3 && tokio::time::Instant::now() < deadline {
            if let Ok(Ok(QueueEvent::TaskCompleted { output_path, .. })) =
                tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
            {
                assert!(output_path.exists());
                completed += 1;
            }
        }
        assert_eq!(completed, 3);

        let tasks = queue.list_tasks().await;
        assert!(tasks
            .iter()
            .all(|t| matches!(t.progress.status, DownloadStatus::Completed)));
    }

    #[tokio::test]
    async fn queue_supports_pause_resume_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(MockEngine::new(MockEngineConfig {
            steps: 8,
            step_delay: Duration::from_millis(25),
            total_bytes: 8000,
            create_output_file: true,
        }));
        let queue = QueueManager::new(engine, 1);
        let mut rx = queue.subscribe();

        let snap = queue
            .enqueue(DownloadRequest::new(
                "https://example.com/watch?v=pausable",
                QualityPreset::AudioMp3,
                dir.path().to_path_buf(),
            ))
            .await
            .unwrap();

        tokio::time::sleep(Duration::from_millis(40)).await;
        queue.pause(snap.id).await.unwrap();
        let paused = queue.get_task(snap.id).await.unwrap();
        assert_eq!(paused.progress.status, DownloadStatus::Paused);

        queue.resume(snap.id).await.unwrap();

        let mut completed = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !completed && tokio::time::Instant::now() < deadline {
            if let Ok(Ok(QueueEvent::TaskCompleted { task_id, .. })) =
                tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
            {
                if task_id == snap.id {
                    completed = true;
                }
            }
        }
        assert!(completed);
    }

    #[tokio::test]
    async fn queue_handles_engine_failure_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(MockEngine::new(MockEngineConfig {
            steps: 2,
            step_delay: Duration::from_millis(5),
            ..Default::default()
        }));
        engine.fail_for("broken-video").await;

        let queue = QueueManager::new(engine, 2);
        let mut rx = queue.subscribe();

        let snap = queue
            .enqueue(DownloadRequest::new(
                "https://example.com/broken-video",
                QualityPreset::BestVideo,
                dir.path().to_path_buf(),
            ))
            .await
            .unwrap();

        let mut saw_failed = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !saw_failed && tokio::time::Instant::now() < deadline {
            if let Ok(Ok(QueueEvent::TaskFailed { task_id, .. })) =
                tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
            {
                if task_id == snap.id {
                    saw_failed = true;
                }
            }
        }
        assert!(saw_failed);
    }
}
