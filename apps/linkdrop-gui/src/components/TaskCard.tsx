import {
  AlertCircle,
  CheckCircle2,
  Film,
  FolderOpen,
  Loader2,
  Music,
  Pause,
  Play,
  RotateCcw,
  Trash2,
  X,
} from "lucide-react";
import { formatBytes, qualityLabel, type TaskSnapshot } from "../types";

interface TaskCardProps {
  task: TaskSnapshot;
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onCancel: (id: string) => void;
  onRemove: (id: string) => void;
  onOpenFolder: (path?: string | null) => void;
}

export function TaskCard({
  task,
  onPause,
  onResume,
  onCancel,
  onRemove,
  onOpenFolder,
}: TaskCardProps) {
  const { status, percent, speed_text, eta_text, total_bytes } = task.progress;
  const state = status.state;
  const isAudio =
    task.request.quality === "audio_mp3" || task.request.quality === "audio_m4a";
  const title = task.metadata?.title || task.request.url;
  const uploader = task.metadata?.uploader;
  const thumbnail = task.metadata?.thumbnail;
  const sizeStr = formatBytes(total_bytes ?? task.metadata?.filesize_approx);

  const isActive =
    state === "queued" ||
    state === "fetching_metadata" ||
    state === "downloading" ||
    state === "post_processing";
  const isCompleted = state === "completed";
  const isPaused = state === "paused";
  const isFailed = state === "failed";
  const isCancelled = state === "cancelled";

  const clampedPercent = Math.max(0, Math.min(100, percent));

  const barColor = isCompleted
    ? "bg-emerald-400"
    : isFailed
      ? "bg-rose-400"
      : isPaused
        ? "bg-amber-400"
        : state === "post_processing"
          ? "bg-violet-400"
          : "bg-sky-400";

  return (
    <article className="group rounded-2xl border border-zinc-800/80 bg-zinc-900/60 p-3.5 transition hover:border-zinc-700/80">
      <div className="flex items-start gap-3.5">
        {/* Thumbnail / Fallback */}
        <div className="relative h-14 w-24 shrink-0 overflow-hidden rounded-xl border border-zinc-800 bg-zinc-950 flex items-center justify-center">
          {thumbnail ? (
            <img
              src={thumbnail}
              alt={title}
              className="h-full w-full object-cover"
              loading="lazy"
            />
          ) : isAudio ? (
            <Music className="h-5 w-5 text-sky-400/80" />
          ) : (
            <Film className="h-5 w-5 text-zinc-500" />
          )}
          <span className="absolute bottom-1 right-1 rounded bg-zinc-950/85 px-1.5 py-0.5 text-[10px] font-medium text-zinc-200 backdrop-blur">
            {qualityLabel(task.request.quality)}
          </span>
        </div>

        {/* Main Info & Progress */}
        <div className="min-w-0 flex-1">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <h3 className="truncate text-sm font-medium text-zinc-100" title={title}>
                {title}
              </h3>
              <p className="mt-0.5 flex items-center gap-1.5 text-xs text-zinc-400 truncate">
                {uploader && <span className="truncate">{uploader}</span>}
                {uploader && sizeStr && <span>·</span>}
                {sizeStr && <span>{sizeStr}</span>}
                {!uploader && !sizeStr && (
                  <span className="truncate">{task.request.url}</span>
                )}
              </p>
            </div>

            {/* Action Controls */}
            <div className="flex shrink-0 items-center gap-1">
              {isCompleted && (
                <button
                  type="button"
                  onClick={() => onOpenFolder(task.output_path ?? task.request.output_dir)}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-1 text-xs font-medium text-emerald-300 transition hover:bg-emerald-500/20"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  Open Folder
                </button>
              )}

              {isActive && (
                <button
                  type="button"
                  onClick={() => onPause(task.id)}
                  title="Pause"
                  className="rounded-lg p-1.5 text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100"
                >
                  <Pause className="h-4 w-4" />
                </button>
              )}

              {(isPaused || isFailed || isCancelled) && (
                <button
                  type="button"
                  onClick={() => onResume(task.id)}
                  title={isPaused ? "Resume" : "Retry"}
                  className="rounded-lg p-1.5 text-zinc-400 transition hover:bg-zinc-800 hover:text-sky-300"
                >
                  {isPaused ? <Play className="h-4 w-4" /> : <RotateCcw className="h-4 w-4" />}
                </button>
              )}

              {isActive || isPaused ? (
                <button
                  type="button"
                  onClick={() => onCancel(task.id)}
                  title="Cancel"
                  className="rounded-lg p-1.5 text-zinc-400 transition hover:bg-rose-500/15 hover:text-rose-300"
                >
                  <X className="h-4 w-4" />
                </button>
              ) : (
                <button
                  type="button"
                  onClick={() => onRemove(task.id)}
                  title="Remove from list"
                  className="rounded-lg p-1.5 text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-200"
                >
                  <Trash2 className="h-4 w-4" />
                </button>
              )}
            </div>
          </div>

          {/* Progress Bar */}
          <div className="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-zinc-800/90">
            <div
              className={`h-full rounded-full transition-all duration-200 ${barColor}`}
              style={{
                width:
                  state === "fetching_metadata" || state === "queued"
                    ? "12%"
                    : `${clampedPercent}%`,
              }}
            />
          </div>

          {/* Telemetry Footer */}
          <div className="mt-1.5 flex items-center justify-between text-[11px] text-zinc-400">
            <span className="inline-flex items-center gap-1.5">
              {state === "fetching_metadata" && (
                <>
                  <Loader2 className="h-3 w-3 animate-spin text-sky-400" />
                  Fetching metadata…
                </>
              )}
              {state === "queued" && "Queued"}
              {state === "downloading" && (
                <>
                  <span className="font-medium text-sky-300">
                    {clampedPercent.toFixed(1)}%
                  </span>
                  {speed_text && <span>· {speed_text}</span>}
                </>
              )}
              {state === "post_processing" && (
                <>
                  <Loader2 className="h-3 w-3 animate-spin text-violet-400" />
                  Merging / converting…
                </>
              )}
              {isPaused && (
                <span className="text-amber-300">
                  Paused at {clampedPercent.toFixed(0)}%
                </span>
              )}
              {isCompleted && (
                <span className="inline-flex items-center gap-1 text-emerald-300">
                  <CheckCircle2 className="h-3.5 w-3.5" />
                  Completed
                </span>
              )}
              {isFailed && (
                <span
                  className="inline-flex items-center gap-1 text-rose-300 truncate max-w-[360px]"
                  title={status.detail}
                >
                  <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                  {status.detail}
                </span>
              )}
              {isCancelled && <span className="text-zinc-500">Cancelled</span>}
            </span>

            {state === "downloading" && eta_text && (
              <span className="tabular-nums text-zinc-400">ETA {eta_text}</span>
            )}
          </div>
        </div>
      </div>
    </article>
  );
}
