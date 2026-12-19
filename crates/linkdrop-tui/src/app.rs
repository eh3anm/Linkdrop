use std::path::PathBuf;

use linkdrop_core::{
    extract_urls_from_text, DownloadStatus, QualityPreset, QueueEvent, QueueManager, TaskSnapshot,
};

/// Active keyboard input mode for the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Navigating the queue and triggering single-key shortcuts.
    Normal,
    /// Typing or pasting a URL into the input bar.
    EditingUrl,
}

/// Core state container for the LinkDrop TUI.
pub struct App {
    pub input_mode: InputMode,
    pub url_input: String,
    pub quality: QualityPreset,
    pub output_dir: PathBuf,
    pub engine_label: String,
    pub tasks: Vec<TaskSnapshot>,
    pub selected: usize,
    pub status_message: Option<String>,
    pub should_quit: bool,
}

impl App {
    pub fn new(output_dir: PathBuf, engine_label: String) -> Self {
        Self {
            input_mode: InputMode::Normal,
            url_input: String::new(),
            quality: QualityPreset::BestVideo,
            output_dir,
            engine_label,
            tasks: Vec::new(),
            selected: 0,
            status_message: Some(
                "Press 'a' to add a URL, 'f' to cycle format, 'q' to quit.".into(),
            ),
            should_quit: false,
        }
    }

    /// Synchronizes local task list from [`QueueManager`].
    pub async fn sync_tasks(&mut self, queue: &QueueManager) {
        self.tasks = queue.list_tasks().await;
        if self.tasks.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.tasks.len() {
            self.selected = self.tasks.len() - 1;
        }
    }

    /// Applies an incremental [`QueueEvent`] directly to the in-memory task list for low-latency redraws.
    pub fn apply_event(&mut self, event: QueueEvent) {
        match event {
            QueueEvent::TaskAdded { task } => {
                self.tasks.push(*task);
                self.selected = self.tasks.len().saturating_sub(1);
            }
            QueueEvent::MetadataFetched { task_id, metadata } => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    t.metadata = Some(metadata);
                }
            }
            QueueEvent::ProgressUpdated { progress } => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == progress.task_id) {
                    t.progress = progress;
                }
            }
            QueueEvent::TaskStatusChanged { task_id, status } => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    t.progress.status = status;
                }
            }
            QueueEvent::TaskCompleted {
                task_id,
                output_path,
            } => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    t.output_path = Some(output_path.clone());
                    t.progress.percent = 100.0;
                    t.progress.status = DownloadStatus::Completed;
                    self.status_message = Some(format!("Completed: {}", output_path.display()));
                }
            }
            QueueEvent::TaskFailed { task_id, error } => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    t.progress.status = DownloadStatus::Failed(error.clone());
                    self.status_message = Some(format!("Download failed: {error}"));
                }
            }
            QueueEvent::TaskCancelled { task_id } => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == task_id) {
                    t.progress.status = DownloadStatus::Cancelled;
                }
            }
            QueueEvent::TaskRemoved { task_id } => {
                self.tasks.retain(|t| t.id != task_id);
                if self.tasks.is_empty() {
                    self.selected = 0;
                } else if self.selected >= self.tasks.len() {
                    self.selected = self.tasks.len() - 1;
                }
            }
        }
    }

    pub fn select_next(&mut self) {
        if !self.tasks.is_empty() {
            self.selected = (self.selected + 1) % self.tasks.len();
        }
    }

    pub fn select_previous(&mut self) {
        if !self.tasks.is_empty() {
            if self.selected == 0 {
                self.selected = self.tasks.len() - 1;
            } else {
                self.selected -= 1;
            }
        }
    }

    pub fn cycle_quality(&mut self) {
        self.quality = self.quality.next();
        self.status_message = Some(format!("Format set to {}", self.quality.label()));
    }

    pub fn selected_task(&self) -> Option<&TaskSnapshot> {
        self.tasks.get(self.selected)
    }

    /// Submits the current `url_input` buffer to the queue (supports single or multiple pasted URLs).
    pub async fn submit_url(&mut self, queue: &QueueManager) {
        let raw = self.url_input.trim().to_string();
        if raw.is_empty() {
            self.input_mode = InputMode::Normal;
            return;
        }

        let urls = extract_urls_from_text(&raw);
        if urls.is_empty() {
            self.status_message = Some("Please enter a valid http:// or https:// URL.".into());
            return;
        }

        match queue
            .enqueue_from_text(&raw, self.quality, self.output_dir.clone())
            .await
        {
            Ok(added) => {
                let count = added.len();
                self.status_message = Some(format!(
                    "Queued {count} {} ({})",
                    if count == 1 { "download" } else { "downloads" },
                    self.quality.label()
                ));
                self.url_input.clear();
                self.input_mode = InputMode::Normal;
            }
            Err(err) => {
                self.status_message = Some(format!("Error: {err}"));
            }
        }
    }

    /// Cancels the currently selected task.
    pub async fn cancel_selected(&mut self, queue: &QueueManager) {
        if let Some(task) = self.selected_task().cloned() {
            if task.progress.status.is_terminal() {
                if let Err(err) = queue.remove(task.id).await {
                    self.status_message = Some(format!("Remove error: {err}"));
                } else {
                    self.status_message = Some("Removed finished task.".into());
                }
            } else if let Err(err) = queue.cancel(task.id).await {
                self.status_message = Some(format!("Cancel error: {err}"));
            } else {
                self.status_message = Some("Cancelled download.".into());
            }
        }
    }

    /// Toggles pause/resume on the currently selected task.
    pub async fn toggle_pause_selected(&mut self, queue: &QueueManager) {
        let Some(task) = self.selected_task().cloned() else {
            return;
        };

        let result = match task.progress.status {
            DownloadStatus::Paused | DownloadStatus::Failed(_) | DownloadStatus::Cancelled => {
                queue.resume(task.id).await.map(|_| "Resumed download.")
            }
            DownloadStatus::Completed => Ok("Download already completed."),
            _ => queue.pause(task.id).await.map(|_| "Paused download."),
        };

        match result {
            Ok(msg) => self.status_message = Some(msg.into()),
            Err(err) => self.status_message = Some(format!("Action error: {err}")),
        }
    }

    /// Clears all completed, failed, and cancelled items from the queue.
    pub async fn clear_finished(&mut self, queue: &QueueManager) {
        let removed = queue.clear_finished().await;
        if removed.is_empty() {
            self.status_message = Some("No finished downloads to clear.".into());
        } else {
            self.status_message = Some(format!("Cleared {} finished item(s).", removed.len()));
        }
    }
}
