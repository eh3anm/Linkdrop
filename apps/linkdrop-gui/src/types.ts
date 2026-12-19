export type QualityPreset =
  | "best_video"
  | "video_1080p"
  | "video_720p"
  | "audio_mp3"
  | "audio_m4a";

export interface MediaMetadata {
  id: string;
  title: string;
  uploader?: string | null;
  duration_secs?: number | null;
  thumbnail?: string | null;
  webpage_url: string;
  filesize_approx?: number | null;
  extractor?: string | null;
}

export type DownloadStatus =
  | { state: "queued" }
  | { state: "fetching_metadata" }
  | { state: "downloading" }
  | { state: "post_processing" }
  | { state: "paused" }
  | { state: "completed" }
  | { state: "failed"; detail: string }
  | { state: "cancelled" };

export interface DownloadProgress {
  task_id: string;
  percent: number;
  downloaded_bytes?: number | null;
  total_bytes?: number | null;
  speed_bytes_per_sec?: number | null;
  speed_text?: string | null;
  eta_secs?: number | null;
  eta_text?: string | null;
  status: DownloadStatus;
  filename?: string | null;
}

export interface DownloadRequest {
  url: string;
  quality: QualityPreset;
  output_dir: string;
  filename_template?: string | null;
}

export interface TaskSnapshot {
  id: string;
  request: DownloadRequest;
  metadata?: MediaMetadata | null;
  progress: DownloadProgress;
  output_path?: string | null;
  created_at: string;
  updated_at: string;
}

export type QueueEvent =
  | { type: "task_added"; task: TaskSnapshot }
  | { type: "metadata_fetched"; task_id: string; metadata: MediaMetadata }
  | { type: "progress_updated"; progress: DownloadProgress }
  | { type: "task_status_changed"; task_id: string; status: DownloadStatus }
  | { type: "task_completed"; task_id: string; output_path: string }
  | { type: "task_failed"; task_id: string; error: string }
  | { type: "task_cancelled"; task_id: string }
  | { type: "task_removed"; task_id: string };

export interface ResolvedBinary {
  path: string;
  source: "managed_local" | "system_path";
}

export interface EngineStatus {
  yt_dlp?: ResolvedBinary | null;
  yt_dlp_version?: string | null;
  ffmpeg?: ResolvedBinary | null;
  managed_bin_dir: string;
}

export interface AppInfo {
  version: string;
  output_dir: string;
  engine_status: EngineStatus;
  mock_mode: boolean;
}

export interface UpdateOutcome {
  binary_path: string;
  previous_version?: string | null;
  current_version?: string | null;
  downloaded_bytes: number;
  message: string;
}

export const QUALITY_OPTIONS: {
  value: QualityPreset;
  label: string;
  short: string;
  kind: "video" | "audio";
}[] = [
  { value: "best_video", label: "Best Video", short: "Best", kind: "video" },
  { value: "video_1080p", label: "1080p Video", short: "1080p", kind: "video" },
  { value: "video_720p", label: "720p Video", short: "720p", kind: "video" },
  { value: "audio_mp3", label: "Audio MP3", short: "MP3", kind: "audio" },
  { value: "audio_m4a", label: "Audio M4A", short: "M4A", kind: "audio" },
];

export function formatBytes(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return "";
  const units = ["B", "KiB", "MiB", "GiB"];
  let val = bytes;
  let i = 0;
  while (val >= 1024 && i < units.length - 1) {
    val /= 1024;
    i += 1;
  }
  return i === 0 ? `${Math.round(val)} B` : `${val.toFixed(1)} ${units[i]}`;
}

export function qualityLabel(preset: QualityPreset): string {
  return QUALITY_OPTIONS.find((q) => q.value === preset)?.label ?? preset;
}
