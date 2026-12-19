import { useState, type DragEvent, type FormEvent } from "react";
import { ArrowDownToLine, Film, Music, Sparkles, Upload } from "lucide-react";
import { QUALITY_OPTIONS, type QualityPreset } from "../types";

interface DropZoneProps {
  quality: QualityPreset;
  onQualityChange: (quality: QualityPreset) => void;
  onDropText: (text: string) => void;
  isNativeDragging: boolean;
  isSubmitting: boolean;
}

export function DropZone({
  quality,
  onQualityChange,
  onDropText,
  isNativeDragging,
  isSubmitting,
}: DropZoneProps) {
  const [urlInput, setUrlInput] = useState("");
  const [isHtmlDragging, setIsHtmlDragging] = useState(false);
  const isDragging = isNativeDragging || isHtmlDragging;

  const isAudioMode = quality === "audio_mp3" || quality === "audio_m4a";

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = urlInput.trim();
    if (!trimmed) return;
    onDropText(trimmed);
    setUrlInput("");
  };

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
    if (!isHtmlDragging) setIsHtmlDragging(true);
  };

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
      setIsHtmlDragging(false);
    }
  };

  const handleDrop = async (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setIsHtmlDragging(false);

    // 1. Handle dropped .txt files containing URLs
    const files = Array.from(e.dataTransfer.files);
    const txtFiles = files.filter(
      (f) => f.name.toLowerCase().endsWith(".txt") || f.type === "text/plain",
    );
    if (txtFiles.length > 0) {
      const contents = await Promise.all(txtFiles.map((f) => f.text()));
      const combined = contents.join("\n").trim();
      if (combined) {
        onDropText(combined);
        return;
      }
    }

    // 2. Handle URLs dragged directly from a browser address bar or link
    const uriList = e.dataTransfer.getData("text/uri-list");
    const plain = e.dataTransfer.getData("text/plain");
    const droppedText = (uriList || plain).trim();
    if (droppedText) {
      onDropText(droppedText);
    }
  };

  return (
    <section
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      className={[
        "relative rounded-2xl border transition-all duration-200 p-6",
        isDragging
          ? "border-sky-400 bg-sky-500/10 shadow-[0_0_40px_-10px_rgba(56,189,248,0.45)] scale-[1.005]"
          : "border-zinc-800/90 bg-zinc-900/55 hover:border-zinc-700/90",
      ].join(" ")}
    >
      {/* Prominent Minimalist Drop Target */}
      <div className="flex flex-col items-center text-center">
        <div
          className={[
            "mb-3 flex h-12 w-12 items-center justify-center rounded-2xl border transition-colors",
            isDragging
              ? "border-sky-400/60 bg-sky-500/20 text-sky-300"
              : "border-zinc-800 bg-zinc-950/90 text-sky-400",
          ].join(" ")}
        >
          {isDragging ? <Upload className="h-5 w-5 animate-bounce" /> : <ArrowDownToLine className="h-5 w-5" />}
        </div>

        <h2 className="text-base font-medium tracking-tight text-zinc-100">
          {isDragging ? "Release to start downloading" : "Drop a link, .txt list, or press Ctrl/Cmd+V"}
        </h2>
        <p className="mt-1 text-xs text-zinc-400">
          Drag URLs straight from your browser or paste any supported video or audio link.
        </p>
      </div>

      {/* Inline Paste / Enter Bar */}
      <form onSubmit={handleSubmit} className="mt-5 flex items-center gap-2">
        <input
          type="text"
          value={urlInput}
          onChange={(e) => setUrlInput(e.target.value)}
          placeholder="https://youtube.com/watch?v=..."
          aria-label="Media URL"
          className="flex-1 rounded-xl border border-zinc-800 bg-zinc-950/90 px-3.5 py-2.5 text-sm text-zinc-100 placeholder:text-zinc-500 focus:border-sky-500/70 focus:outline-none focus:ring-2 focus:ring-sky-500/20"
        />
        <button
          type="submit"
          disabled={isSubmitting || urlInput.trim().length === 0}
          className="inline-flex items-center gap-1.5 rounded-xl bg-sky-500 px-4 py-2.5 text-sm font-medium text-zinc-950 transition hover:bg-sky-400 disabled:cursor-not-allowed disabled:opacity-40"
        >
          <Sparkles className="h-4 w-4" />
          Download
        </button>
      </form>

      {/* Quick Video / Audio Mode + Quality Presets */}
      <div className="mt-4 flex flex-wrap items-center justify-between gap-2 pt-3 border-t border-zinc-800/70">
        <div className="inline-flex rounded-lg border border-zinc-800 bg-zinc-950/80 p-0.5 text-xs">
          <button
            type="button"
            onClick={() => onQualityChange(isAudioMode ? "best_video" : quality)}
            className={[
              "inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition",
              !isAudioMode
                ? "bg-zinc-800 text-zinc-100"
                : "text-zinc-400 hover:text-zinc-200",
            ].join(" ")}
          >
            <Film className="h-3.5 w-3.5" />
            Video
          </button>
          <button
            type="button"
            onClick={() => onQualityChange(isAudioMode ? quality : "audio_mp3")}
            className={[
              "inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition",
              isAudioMode
                ? "bg-zinc-800 text-zinc-100"
                : "text-zinc-400 hover:text-zinc-200",
            ].join(" ")}
          >
            <Music className="h-3.5 w-3.5" />
            Audio
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-1">
          {QUALITY_OPTIONS.map((opt) => {
            const active = quality === opt.value;
            return (
              <button
                key={opt.value}
                type="button"
                onClick={() => onQualityChange(opt.value)}
                className={[
                  "rounded-lg px-2.5 py-1 text-xs font-medium transition border",
                  active
                    ? "border-sky-500/50 bg-sky-500/15 text-sky-300"
                    : "border-transparent bg-zinc-950/60 text-zinc-400 hover:text-zinc-200 hover:border-zinc-800",
                ].join(" ")}
              >
                {opt.short}
              </button>
            );
          })}
        </div>
      </div>
    </section>
  );
}
