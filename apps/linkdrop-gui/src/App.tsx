import { useCallback, useEffect, useState } from "react";
import {
  Check,
  Folder,
  RefreshCw,
  Trash2,
  Zap,
} from "lucide-react";
import {
  cancelTask,
  clearFinished,
  enqueueText,
  enqueueTxtFile,
  getAppInfo,
  listTasks,
  openOutputFolder,
  pauseTask,
  pickOutputFolder,
  removeTask,
  resumeTask,
  subscribeNativeFileDrop,
  subscribeQueueEvents,
  updateEngine,
} from "./api";
import { DropZone } from "./components/DropZone";
import { TaskCard } from "./components/TaskCard";
import type { AppInfo, QualityPreset, QueueEvent, TaskSnapshot } from "./types";

function applyQueueEvent(prev: TaskSnapshot[], event: QueueEvent): TaskSnapshot[] {
  switch (event.type) {
    case "task_added":
      if (prev.some((t) => t.id === event.task.id)) return prev;
      return [event.task, ...prev];
    case "metadata_fetched":
      return prev.map((t) =>
        t.id === event.task_id ? { ...t, metadata: event.metadata } : t,
      );
    case "progress_updated":
      return prev.map((t) =>
        t.id === event.progress.task_id ? { ...t, progress: event.progress } : t,
      );
    case "task_status_changed":
      return prev.map((t) =>
        t.id === event.task_id
          ? { ...t, progress: { ...t.progress, status: event.status } }
          : t,
      );
    case "task_completed":
      return prev.map((t) =>
        t.id === event.task_id
          ? {
              ...t,
              output_path: event.output_path,
              progress: {
                ...t.progress,
                percent: 100,
                status: { state: "completed" },
              },
            }
          : t,
      );
    case "task_failed":
      return prev.map((t) =>
        t.id === event.task_id
          ? {
              ...t,
              progress: {
                ...t.progress,
                status: { state: "failed", detail: event.error },
              },
            }
          : t,
      );
    case "task_cancelled":
      return prev.map((t) =>
        t.id === event.task_id
          ? {
              ...t,
              progress: { ...t.progress, status: { state: "cancelled" } },
            }
          : t,
      );
    case "task_removed":
      return prev.filter((t) => t.id !== event.task_id);
  }
}

export function App() {
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [tasks, setTasks] = useState<TaskSnapshot[]>([]);
  const [quality, setQuality] = useState<QualityPreset>("best_video");
  const [isNativeDragging, setIsNativeDragging] = useState(false);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [isUpdatingEngine, setIsUpdatingEngine] = useState(false);
  const [toast, setToast] = useState<{ text: string; isError?: boolean } | null>(
    null,
  );

  const showToast = useCallback((text: string, isError = false) => {
    setToast({ text, isError });
    window.setTimeout(() => {
      setToast((curr) => (curr?.text === text ? null : curr));
    }, 3500);
  }, []);

  const handleEnqueueText = useCallback(
    async (text: string) => {
      if (!text.trim()) return;
      setIsSubmitting(true);
      try {
        const added = await enqueueText(text, quality, appInfo?.output_dir);
        if (added.length > 0) {
          setTasks((prev) => {
            const existing = new Set(prev.map((t) => t.id));
            const fresh = added.filter((t) => !existing.has(t.id));
            return [...fresh.reverse(), ...prev];
          });
          showToast(
            `Queued ${added.length} ${added.length === 1 ? "download" : "downloads"}`,
          );
        }
      } catch (err) {
        showToast(String(err), true);
      } finally {
        setIsSubmitting(false);
      }
    },
    [quality, appInfo?.output_dir, showToast],
  );

  const handleNativeDroppedFiles = useCallback(
    async (paths: string[]) => {
      const txtPaths = paths.filter((p) => p.toLowerCase().endsWith(".txt"));
      if (txtPaths.length === 0) {
        showToast("Drop a .txt file containing URLs, or drag a link from your browser.", true);
        return;
      }

      let total = 0;
      for (const path of txtPaths) {
        try {
          const added = await enqueueTxtFile(path, quality, appInfo?.output_dir);
          total += added.length;
        } catch (err) {
          showToast(String(err), true);
        }
      }
      if (total > 0) {
        showToast(`Queued ${total} link(s) from ${txtPaths.length} file(s)`);
      }
    },
    [quality, appInfo?.output_dir, showToast],
  );

  // Bootstrap initial app info, existing tasks, and real-time Tauri event streams.
  useEffect(() => {
    let active = true;
    let unlistenEvents: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;

    (async () => {
      const [info, initialTasks] = await Promise.all([getAppInfo(), listTasks()]);
      if (!active) return;
      setAppInfo(info);
      setTasks(initialTasks.reverse());

      unlistenEvents = await subscribeQueueEvents((ev) => {
        setTasks((prev) => applyQueueEvent(prev, ev));
      });
      unlistenDrop = await subscribeNativeFileDrop(
        setIsNativeDragging,
        handleNativeDroppedFiles,
      );
    })();

    return () => {
      active = false;
      unlistenEvents?.();
      unlistenDrop?.();
    };
  }, [handleNativeDroppedFiles]);

  // Global Ctrl/Cmd+V paste listener so pasting anywhere starts downloading immediately.
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable)
      ) {
        return;
      }
      const pasted = e.clipboardData?.getData("text/plain")?.trim();
      if (pasted && (pasted.includes("http://") || pasted.includes("https://"))) {
        e.preventDefault();
        void handleEnqueueText(pasted);
      }
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [handleEnqueueText]);

  const handleChooseFolder = async () => {
    const picked = await pickOutputFolder(appInfo?.output_dir);
    if (picked) {
      setAppInfo((prev) => (prev ? { ...prev, output_dir: picked } : prev));
      showToast(`Saving downloads to ${picked}`);
    }
  };

  const handleUpdateEngine = async () => {
    setIsUpdatingEngine(true);
    try {
      const outcome = await updateEngine();
      const refreshed = await getAppInfo();
      setAppInfo(refreshed);
      showToast(outcome.message);
    } catch (err) {
      showToast(`Engine update failed: ${err}`, true);
    } finally {
      setIsUpdatingEngine(false);
    }
  };

  const finishedCount = tasks.filter((t) =>
    ["completed", "failed", "cancelled"].includes(t.progress.status.state),
  ).length;

  const ytVersion = appInfo?.engine_status.yt_dlp_version;

  return (
    <div className="min-h-screen bg-zinc-950 text-zinc-100 flex flex-col">
      {/* Minimalist Top Bar */}
      <header className="sticky top-0 z-10 border-b border-zinc-900 bg-zinc-950/85 backdrop-blur-md">
        <div className="mx-auto flex max-w-3xl items-center justify-between px-5 py-3.5">
          <div className="flex items-center gap-2.5">
            <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-sky-500/15 text-sky-400 border border-sky-500/30">
              <Zap className="h-4 w-4" />
            </div>
            <div>
              <h1 className="text-sm font-semibold tracking-tight text-zinc-100 leading-none">
                LinkDrop
              </h1>
              <p className="mt-0.5 text-[11px] text-zinc-500 leading-none">
                Drop. Download. Done.
              </p>
            </div>
          </div>

          <div className="flex items-center gap-2">
            {/* Output Directory Pill */}
            <button
              type="button"
              onClick={handleChooseFolder}
              title={appInfo?.output_dir ?? "Choose output folder"}
              className="inline-flex max-w-[190px] items-center gap-1.5 rounded-lg border border-zinc-800 bg-zinc-900/70 px-2.5 py-1.5 text-xs text-zinc-300 transition hover:border-zinc-700 hover:text-zinc-100"
            >
              <Folder className="h-3.5 w-3.5 shrink-0 text-zinc-400" />
              <span className="truncate">
                {appInfo?.output_dir.split(/[\\/]/).filter(Boolean).pop() || "Downloads"}
              </span>
            </button>

            {/* Engine Status / Update Button */}
            <button
              type="button"
              onClick={handleUpdateEngine}
              disabled={isUpdatingEngine}
              title="Check or update yt-dlp engine"
              className="inline-flex items-center gap-1.5 rounded-lg border border-zinc-800 bg-zinc-900/70 px-2.5 py-1.5 text-xs text-zinc-300 transition hover:border-sky-500/40 hover:text-sky-300 disabled:opacity-50"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${isUpdatingEngine ? "animate-spin text-sky-400" : "text-zinc-400"}`}
              />
              <span>{ytVersion ? `yt-dlp ${ytVersion}` : "Engine Ready"}</span>
            </button>
          </div>
        </div>
      </header>

      {/* Main Content */}
      <main className="mx-auto flex w-full max-w-3xl flex-1 flex-col gap-5 px-5 py-5">
        <DropZone
          quality={quality}
          onQualityChange={setQuality}
          onDropText={handleEnqueueText}
          isNativeDragging={isNativeDragging}
          isSubmitting={isSubmitting}
        />

        {/* Queue Section */}
        <section className="flex flex-1 flex-col gap-2.5">
          <div className="flex items-center justify-between px-1">
            <h2 className="text-xs font-medium uppercase tracking-wider text-zinc-400">
              Queue {tasks.length > 0 ? `(${tasks.length})` : ""}
            </h2>
            {finishedCount > 0 && (
              <button
                type="button"
                onClick={() => void clearFinished()}
                className="inline-flex items-center gap-1 text-xs text-zinc-500 transition hover:text-zinc-200"
              >
                <Trash2 className="h-3.5 w-3.5" />
                Clear finished
              </button>
            )}
          </div>

          {tasks.length === 0 ? (
            <div className="flex flex-1 flex-col items-center justify-center rounded-2xl border border-dashed border-zinc-800/80 py-14 text-center">
              <p className="text-sm text-zinc-400">Your queue is empty</p>
              <p className="mt-1 text-xs text-zinc-500">
                Paste a link anywhere or drag one into the drop zone above.
              </p>
            </div>
          ) : (
            <div className="flex flex-col gap-2.5 pb-6">
              {tasks.map((task) => (
                <TaskCard
                  key={task.id}
                  task={task}
                  onPause={(id) => void pauseTask(id)}
                  onResume={(id) => void resumeTask(id)}
                  onCancel={(id) => void cancelTask(id)}
                  onRemove={(id) => void removeTask(id)}
                  onOpenFolder={(path) => void openOutputFolder(path)}
                />
              ))}
            </div>
          )}
        </section>
      </main>

      {/* Toast Notification */}
      {toast && (
        <div className="fixed bottom-4 right-4 z-50">
          <div
            className={[
              "inline-flex items-center gap-2 rounded-xl border px-3.5 py-2 text-xs font-medium shadow-xl backdrop-blur",
              toast.isError
                ? "border-rose-500/40 bg-rose-950/90 text-rose-200"
                : "border-zinc-700 bg-zinc-900/95 text-zinc-100",
            ].join(" ")}
          >
            {!toast.isError && <Check className="h-3.5 w-3.5 text-sky-400" />}
            <span>{toast.text}</span>
          </div>
        </div>
      )}
    </div>
  );
}

export default App;
