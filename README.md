# LinkDrop

> **Drop. Download. Done.**

An open-source, cross-platform, minimalist universal media downloader written in Rust and powered by [`yt-dlp`](https://github.com/yt-dlp/yt-dlp).

LinkDrop gives you one shared async Rust engine (`linkdrop-core`) across three native interfaces:
- **CLI (`ldrop`)** — fast, ergonomic command-line downloader with live progress bars
- **TUI (`ldrop-tui`)** — sleek `ratatui` terminal workspace with queue controls and format cycling
- **Desktop GUI (`LinkDrop`)** — dark-mode-first **Tauri v2** app built around Drag & Drop (drag browser URLs, drop `.txt` link lists, or press `Ctrl/Cmd+V`)

---

## Features

- **Zero-Friction Auto-Bootstrap:** Automatically detects `yt-dlp` and `ffmpeg` in your system `PATH` or LinkDrop's managed local bin directory. If `yt-dlp` is missing, LinkDrop downloads the official release binary for your OS/architecture directly from GitHub Releases and supports one-command updates (`ldrop engine update`).
- **Real-Time Telemetry:** Parses `yt-dlp --dump-json` metadata and streams structured live progress (percentage, speed, ETA, size, post-processing state) over async channels.
- **Concurrent Queue Manager:** Multi-download concurrency control, pause/resume (continuing `.part` files), cancellation, bulk `.txt` ingestion, and clean quality presets:
  - `best` — Best Video (merged MP4)
  - `1080p` — Full HD Video
  - `720p` — HD Video
  - `mp3` — Audio Only (MP3)
  - `m4a` — Audio Only (M4A)
- **Cloud-Testable Architecture:** Includes a deterministic `MockEngine` so every layer (`core`, `cli`, `tui`, `gui`) can be tested offline without live YouTube access.

---

## Architecture (Cargo Workspace)

```text
Linkdrop/
├── crates/
│   ├── linkdrop-core/   # Async Tokio engine, yt-dlp/ffmpeg bootstrapper, progress parser, QueueManager, MockEngine
│   ├── linkdrop-cli/    # `ldrop` CLI (clap + indicatif)
│   └── linkdrop-tui/    # `ldrop-tui` interactive terminal UI (ratatui + crossterm)
├── apps/
│   └── linkdrop-gui/    # Tauri v2 desktop app (Rust backend + Vite/React/Tailwind v4 frontend)
└── .github/workflows/
    ├── ci.yml           # fmt, clippy, cargo test, and Tauri GUI build checks
    └── release.yml      # Cross-platform releases (Windows x86_64, Linux x86_64, macOS Universal)
```

---

## Quick Start

### 1. CLI (`ldrop`)

```bash
# Quick download (Best Video, auto-bootstraps yt-dlp if missing)
ldrop "https://www.youtube.com/watch?v=dQw4w9WgXcQ"

# Audio only (MP3 by default, or combine with -q m4a)
ldrop "https://www.youtube.com/watch?v=dQw4w9WgXcQ" -a

# Specific quality preset & custom output folder
ldrop "https://www.youtube.com/watch?v=dQw4w9WgXcQ" -q 1080p -o ~/Videos

# Batch download from a text file of URLs (one URL per line)
ldrop -i links.txt -c 4

# Inspect metadata without downloading
ldrop info "https://www.youtube.com/watch?v=dQw4w9WgXcQ"

# Check engine status or self-update yt-dlp
ldrop engine status
ldrop engine update

# Launch the interactive Terminal UI
ldrop tui
```

### 2. Terminal UI (`ldrop-tui`)

```bash
cargo run --bin ldrop-tui
# or offline demo mode using MockEngine:
cargo run --bin ldrop-tui -- --mock
```

**Keyboard Shortcuts:**
| Key | Action |
| --- | --- |
| `a` | Focus URL input box (paste single or multiple links, press `Enter`) |
| `f` / `Tab` | Cycle quality preset (`Best Video` → `1080p` → `720p` → `MP3` → `M4A`) |
| `p` / `Space` | Pause / Resume selected download |
| `x` / `Del` | Cancel active download or remove finished item |
| `c` | Clear all finished downloads |
| `↑` / `↓` (`k` / `j`) | Navigate download queue |
| `q` | Quit |

### 3. Desktop App (`LinkDrop` — Tauri v2)

```bash
cd apps/linkdrop-gui
npm install
npm run tauri dev
```

- **Drag & Drop** links directly from Chrome, Firefox, or Safari into the window.
- **Drop `.txt` files** containing newline-separated URLs for instant batch downloads.
- **Press `Ctrl/Cmd+V`** anywhere in the window to immediately enqueue clipboard links.
- Click **Open Folder** on any completed card to reveal the downloaded file in your OS file manager.
- Run with `LINKDROP_MOCK=1 npm run tauri dev` to test the desktop app offline with `MockEngine`.

---

## Building & Testing from Source

### Prerequisites
- Rust stable toolchain (`1.78+`)
- Node.js `22+` (for `linkdrop-gui`)
- On Linux for Tauri v2 GUI builds:
  ```bash
  sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev patchelf
  ```
- Optional: `ffmpeg` on `PATH` (recommended by `yt-dlp` for merging 1080p+/4K video+audio streams and converting MP3/M4A).

### Verification Commands

```bash
# Format, lint, and test core + CLI + TUI
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# Build GUI frontend and verify Tauri Rust backend
cd apps/linkdrop-gui
npm ci && npm run build
cd src-tauri
cargo fmt -- --check && cargo clippy --all-targets -- -D warnings && cargo test
```

---

## Releases

Pushing a version tag (e.g., `git tag v0.1.0 && git push origin v0.1.0`) triggers [`.github/workflows/release.yml`](.github/workflows/release.yml), which builds and publishes:
- `ldrop` & `ldrop-tui` archives for **Linux (x86_64)**, **Windows (x86_64)**, and **macOS (Universal ARM64 + x86_64)**
- **LinkDrop** Tauri v2 desktop installers (`.AppImage`/`.deb`, `.exe`/`.msi`, Universal `.dmg`)

---

## License

Licensed under the [MIT License](LICENSE).
