import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type { AppInfo, QualityPreset, QueueEvent, TaskSnapshot, UpdateOutcome } from "./types";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
}

export async function getAppInfo(): Promise<AppInfo> {
  if (!isTauriRuntime()) {
    return {
      version: "0.1.0",
      output_dir: "~/Downloads",
      mock_mode: true,
      engine_status: {
        yt_dlp: { path: "mock://yt-dlp", source: "managed_local" },
        yt_dlp_version: "preview-mock",
        ffmpeg: { path: "mock://ffmpeg", source: "system_path" },
        managed_bin_dir: "~/.local/share/linkdrop/bin",
      },
    };
  }
  return invoke<AppInfo>("get_app_info");
}

export async function listTasks(): Promise<TaskSnapshot[]> {
  if (!isTauriRuntime()) return [];
  return invoke<TaskSnapshot[]>("list_tasks");
}

export async function enqueueText(
  text: string,
  quality: QualityPreset,
  outputDir?: string,
): Promise<TaskSnapshot[]> {
  if (!isTauriRuntime()) {
    const now = new Date().toISOString();
    const id = crypto.randomUUID();
    return [
      {
        id,
        request: { url: text.trim(), quality, output_dir: outputDir ?? "~/Downloads" },
        metadata: {
          id: "preview",
          title: text.trim(),
          webpage_url: text.trim(),
        },
        progress: {
          task_id: id,
          percent: 100,
          status: { state: "completed" },
        },
        output_path: `${outputDir ?? "~/Downloads"}/sample.mp4`,
        created_at: now,
        updated_at: now,
      },
    ];
  }
  return invoke<TaskSnapshot[]>("enqueue_text", {
    text,
    quality,
    outputDir: outputDir ?? null,
  });
}

export async function enqueueTxtFile(
  path: string,
  quality: QualityPreset,
  outputDir?: string,
): Promise<TaskSnapshot[]> {
  if (!isTauriRuntime()) return [];
  return invoke<TaskSnapshot[]>("enqueue_txt_file", {
    path,
    quality,
    outputDir: outputDir ?? null,
  });
}

export async function pauseTask(taskId: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("pause_task", { taskId });
}

export async function resumeTask(taskId: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("resume_task", { taskId });
}

export async function cancelTask(taskId: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("cancel_task", { taskId });
}

export async function removeTask(taskId: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("remove_task", { taskId });
}

export async function clearFinished(): Promise<string[]> {
  if (!isTauriRuntime()) return [];
  return invoke<string[]>("clear_finished");
}

export async function updateEngine(): Promise<UpdateOutcome> {
  if (!isTauriRuntime()) {
    return {
      binary_path: "mock://yt-dlp",
      current_version: "preview-mock",
      downloaded_bytes: 0,
      message: "Preview mode: yt-dlp is simulated.",
    };
  }
  return invoke<UpdateOutcome>("update_engine");
}

export async function openOutputFolder(path?: string | null): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("open_output_folder", { path: path ?? null });
}

export async function pickOutputFolder(defaultPath?: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await openDialog({
    directory: true,
    multiple: false,
    defaultPath,
    title: "Select Download Folder",
  });
  if (typeof selected === "string" && selected.length > 0) {
    return invoke<string>("set_output_dir", { path: selected });
  }
  return null;
}

export async function subscribeQueueEvents(
  handler: (event: QueueEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<QueueEvent>("linkdrop://queue-event", (ev) => {
    handler(ev.payload);
  });
}

export async function subscribeNativeFileDrop(
  onHoverChange: (hovering: boolean) => void,
  onFilesDropped: (paths: string[]) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const webview = getCurrentWebview();
  return webview.onDragDropEvent((event) => {
    if (event.payload.type === "over" || event.payload.type === "enter") {
      onHoverChange(true);
    } else if (event.payload.type === "leave") {
      onHoverChange(false);
    } else if (event.payload.type === "drop") {
      onHoverChange(false);
      if (event.payload.paths.length > 0) {
        onFilesDropped(event.payload.paths);
      }
    }
  });
}
