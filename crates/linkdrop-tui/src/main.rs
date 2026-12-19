mod app;
mod ui;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use linkdrop_core::{
    default_download_dir, DownloadEngine, EngineManager, MockEngine, MockEngineConfig,
    QueueManager, YtDlpEngine,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use crate::app::{App, InputMode};

/// LinkDrop TUI (`ldrop-tui`) — Interactive terminal media downloader.
#[derive(Debug, Parser)]
#[command(name = "ldrop-tui", version, about = "LinkDrop Terminal UI")]
struct TuiArgs {
    /// Output directory for downloads (defaults to your Downloads folder).
    #[arg(short = 'o', long = "output")]
    output_dir: Option<PathBuf>,

    /// Maximum concurrent downloads.
    #[arg(short = 'c', long = "concurrency", default_value_t = 3)]
    concurrency: usize,

    /// Use the offline mock download engine (for testing without network).
    #[arg(long = "mock")]
    mock: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = TuiArgs::parse();
    let output_dir = args.output_dir.unwrap_or_else(default_download_dir);

    let (engine, engine_label): (Arc<dyn DownloadEngine>, String) = if args.mock {
        let mock = Arc::new(MockEngine::new(MockEngineConfig {
            steps: 20,
            step_delay: Duration::from_millis(120),
            total_bytes: 25 * 1024 * 1024,
            create_output_file: true,
        }));
        (mock, "mock-engine".to_string())
    } else {
        let manager = EngineManager::new()?;
        let yt_dlp = YtDlpEngine::auto_bootstrap(&manager).await?;
        let ver = yt_dlp
            .version()
            .await
            .unwrap_or_else(|_| "ready".to_string());
        (Arc::new(yt_dlp), format!("yt-dlp {ver}"))
    };

    let queue = QueueManager::new(engine, args.concurrency);
    let mut app = App::new(output_dir, engine_label);

    // Ensure terminal is always restored even on unexpected panics.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = restore_terminal();
        default_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = run_event_loop(&mut terminal, &mut app, &queue).await;

    restore_terminal()?;
    terminal.show_cursor()?;
    res?;
    Ok(())
}

fn restore_terminal() -> io::Result<()> {
    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen, DisableBracketedPaste)?;
    Ok(())
}

async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    queue: &QueueManager,
) -> io::Result<()> {
    let mut queue_rx = queue.subscribe();

    loop {
        terminal.draw(|frame| ui::render(frame, app))?;

        // Drain all pending queue events before polling terminal input.
        loop {
            match queue_rx.try_recv() {
                Ok(ev) => app.apply_event(ev),
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                    app.sync_tasks(queue).await;
                }
                Err(_) => break,
            }
        }

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    handle_key_event(app, queue, key).await;
                }
                Event::Paste(pasted) => {
                    if app.input_mode == InputMode::Normal {
                        app.input_mode = InputMode::EditingUrl;
                    }
                    app.url_input.push_str(pasted.trim());
                }
                _ => {}
            }
        }

        if app.should_quit {
            break;
        }
    }

    Ok(())
}

async fn handle_key_event(app: &mut App, queue: &QueueManager, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return;
    }

    match app.input_mode {
        InputMode::Normal => match key.code {
            KeyCode::Char('q') => app.should_quit = true,
            KeyCode::Char('a') | KeyCode::Char('i') => {
                app.input_mode = InputMode::EditingUrl;
            }
            KeyCode::Char('f') | KeyCode::Tab => app.cycle_quality(),
            KeyCode::Char('x') | KeyCode::Delete => app.cancel_selected(queue).await,
            KeyCode::Char('p') | KeyCode::Char(' ') => app.toggle_pause_selected(queue).await,
            KeyCode::Char('c') => app.clear_finished(queue).await,
            KeyCode::Down | KeyCode::Char('j') => app.select_next(),
            KeyCode::Up | KeyCode::Char('k') => app.select_previous(),
            _ => {}
        },
        InputMode::EditingUrl => match key.code {
            KeyCode::Esc => {
                app.input_mode = InputMode::Normal;
            }
            KeyCode::Enter => {
                app.submit_url(queue).await;
            }
            KeyCode::Backspace => {
                app.url_input.pop();
            }
            KeyCode::Char(c) => {
                app.url_input.push(c);
            }
            _ => {}
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linkdrop_core::QualityPreset;
    use ratatui::backend::TestBackend;

    #[tokio::test]
    async fn tui_renders_and_handles_add_format_and_cancel_keys() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(MockEngine::new(MockEngineConfig {
            steps: 6,
            step_delay: Duration::from_millis(30),
            ..Default::default()
        }));
        let queue = QueueManager::new(engine, 2);
        let mut app = App::new(dir.path().to_path_buf(), "mock-test".into());

        // Cycle format with 'f'
        handle_key_event(&mut app, &queue, KeyEvent::from(KeyCode::Char('f'))).await;
        assert_eq!(app.quality, QualityPreset::Video1080p);

        // Press 'a', enter URL, hit Enter
        handle_key_event(&mut app, &queue, KeyEvent::from(KeyCode::Char('a'))).await;
        assert_eq!(app.input_mode, InputMode::EditingUrl);
        app.url_input = "https://example.com/watch?v=tui_test".into();
        handle_key_event(&mut app, &queue, KeyEvent::from(KeyCode::Enter)).await;
        assert_eq!(app.input_mode, InputMode::Normal);

        app.sync_tasks(&queue).await;
        assert_eq!(app.tasks.len(), 1);

        // Render frame onto headless TestBackend to verify layout never panics
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| ui::render(f, &app)).unwrap();

        // Cancel with 'x' and quit with 'q'
        handle_key_event(&mut app, &queue, KeyEvent::from(KeyCode::Char('x'))).await;
        handle_key_event(&mut app, &queue, KeyEvent::from(KeyCode::Char('q'))).await;
        assert!(app.should_quit);
    }
}
