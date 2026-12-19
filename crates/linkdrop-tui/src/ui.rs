use linkdrop_core::{format_bytes, DownloadStatus, QualityPreset, TaskSnapshot};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Gauge, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{App, InputMode};

const ACCENT: Color = Color::Rgb(56, 189, 248); // Sky-400
const MUTED: Color = Color::Rgb(148, 163, 184); // Slate-400
const BORDER_DIM: Color = Color::Rgb(51, 65, 85); // Slate-700
const SURFACE_SELECTED: Color = Color::Rgb(30, 41, 59); // Slate-800
const SUCCESS: Color = Color::Rgb(74, 222, 128); // Green-400
const WARNING: Color = Color::Rgb(250, 204, 21); // Yellow-400
const DANGER: Color = Color::Rgb(248, 113, 113); // Red-400
const PROCESSING: Color = Color::Rgb(192, 132, 252); // Purple-400

/// Renders the entire LinkDrop terminal UI into the given Ratatui frame.
pub fn render(frame: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3), // Header bar
            Constraint::Length(3), // URL input box
            Constraint::Min(6),    // Active download queue
            Constraint::Length(2), // Status + keyboard shortcuts
        ])
        .split(frame.area());

    render_header(frame, app, chunks[0]);
    render_input_box(frame, app, chunks[1]);
    render_queue(frame, app, chunks[2]);
    render_footer(frame, app, chunks[3]);
}

fn render_header(frame: &mut Frame, app: &App, area: Rect) {
    let active_count = app
        .tasks
        .iter()
        .filter(|t| t.progress.status.is_active())
        .count();
    let total_count = app.tasks.len();

    let header_line = Line::from(vec![
        Span::styled(
            " ↓ LinkDrop ",
            Style::default()
                .fg(Color::Black)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled("Format: ", Style::default().fg(MUTED)),
        Span::styled(
            format!(" {} ", app.quality.label()),
            Style::default()
                .fg(Color::White)
                .bg(Color::Rgb(30, 58, 138))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("   "),
        Span::styled("Engine: ", Style::default().fg(MUTED)),
        Span::styled(&app.engine_label, Style::default().fg(Color::White)),
        Span::raw("   "),
        Span::styled("Queue: ", Style::default().fg(MUTED)),
        Span::styled(
            format!("{active_count} active / {total_count} total"),
            Style::default().fg(ACCENT),
        ),
        Span::raw("   "),
        Span::styled("Dir: ", Style::default().fg(MUTED)),
        Span::styled(
            app.output_dir.to_string_lossy().to_string(),
            Style::default().fg(MUTED),
        ),
    ]);

    let header = Paragraph::new(header_line).block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(BORDER_DIM)),
    );
    frame.render_widget(header, area);
}

fn render_input_box(frame: &mut Frame, app: &App, area: Rect) {
    let is_editing = app.input_mode == InputMode::EditingUrl;
    let border_color = if is_editing { ACCENT } else { BORDER_DIM };
    let title = if is_editing {
        " Paste or Type URL — Enter to Download · Esc to Cancel "
    } else {
        " Drop / Paste URL (press 'a' to add) "
    };

    let content = if app.url_input.is_empty() && !is_editing {
        Line::from(Span::styled(
            "https://youtube.com/watch?v=...  (supports pasting multiple links)",
            Style::default().fg(MUTED),
        ))
    } else {
        Line::from(Span::styled(
            &app.url_input,
            Style::default().fg(Color::White),
        ))
    };

    let input = Paragraph::new(content).block(
        Block::default()
            .title(title)
            .title_style(Style::default().fg(if is_editing { ACCENT } else { MUTED }))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(border_color)),
    );
    frame.render_widget(input, area);

    if is_editing {
        let cursor_x = area.x
            + 1
            + app
                .url_input
                .chars()
                .count()
                .min(area.width.saturating_sub(3) as usize) as u16;
        let cursor_y = area.y + 1;
        frame.set_cursor_position((cursor_x, cursor_y));
    }
}

fn render_queue(frame: &mut Frame, app: &App, area: Rect) {
    let outer = Block::default()
        .title(" Download Queue ")
        .title_style(
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_DIM));

    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    if app.tasks.is_empty() {
        let empty = Paragraph::new(vec![
            Line::raw(""),
            Line::from(Span::styled(
                "No downloads yet.",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "Press 'a' to paste a link and hit Enter to start downloading.",
                Style::default().fg(MUTED),
            )),
            Line::from(Span::styled(
                format!(
                    "Formats available (press 'f'): {}",
                    QualityPreset::all()
                        .iter()
                        .map(|q| q.label())
                        .collect::<Vec<_>>()
                        .join(" · ")
                ),
                Style::default().fg(MUTED),
            )),
        ])
        .alignment(ratatui::layout::Alignment::Center)
        .wrap(Wrap { trim: true });
        frame.render_widget(empty, inner);
        return;
    }

    // Render each task as a 3-line card (title/status row + gauge bar + subtle spacer).
    const CARD_HEIGHT: u16 = 3;
    let visible_cards = (inner.height / CARD_HEIGHT).max(1) as usize;
    let scroll_offset = if app.selected >= visible_cards {
        app.selected + 1 - visible_cards
    } else {
        0
    };

    let visible_slice =
        &app.tasks[scroll_offset..(scroll_offset + visible_cards).min(app.tasks.len())];
    let constraints: Vec<Constraint> = visible_slice
        .iter()
        .map(|_| Constraint::Length(CARD_HEIGHT))
        .chain(std::iter::once(Constraint::Min(0)))
        .collect();

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner);

    for (idx, task) in visible_slice.iter().enumerate() {
        let absolute_idx = scroll_offset + idx;
        let is_selected = absolute_idx == app.selected;
        render_task_card(frame, task, is_selected, rows[idx]);
    }
}

fn render_task_card(frame: &mut Frame, task: &TaskSnapshot, is_selected: bool, area: Rect) {
    if area.height < 2 {
        return;
    }

    let card_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(area);

    let bg = if is_selected {
        SURFACE_SELECTED
    } else {
        Color::Reset
    };

    let title = task
        .metadata
        .as_ref()
        .map(|m| m.title.as_str())
        .unwrap_or(task.request.url.as_str());

    let (status_text, status_color) = status_badge(&task.progress.status);
    let marker = if is_selected { "▸ " } else { "  " };

    let size_part = task
        .progress
        .total_bytes
        .or_else(|| task.metadata.as_ref().and_then(|m| m.filesize_approx))
        .map(format_bytes)
        .unwrap_or_else(|| "--".into());

    let meta_line = Line::from(vec![
        Span::styled(marker, Style::default().fg(ACCENT).bg(bg)),
        Span::styled(
            title,
            Style::default()
                .fg(Color::White)
                .bg(bg)
                .add_modifier(if is_selected {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
        Span::styled("  ", Style::default().bg(bg)),
        Span::styled(
            format!("[{}]", task.request.quality.label()),
            Style::default().fg(MUTED).bg(bg),
        ),
        Span::styled("  ", Style::default().bg(bg)),
        Span::styled(
            status_text,
            Style::default()
                .fg(status_color)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  ({size_part})"),
            Style::default().fg(MUTED).bg(bg),
        ),
    ]);

    frame.render_widget(
        Paragraph::new(meta_line).style(Style::default().bg(bg)),
        card_rows[0],
    );

    let speed = task.progress.speed_text.as_deref().unwrap_or("--");
    let eta = task.progress.eta_text.as_deref().unwrap_or("--");
    let gauge_label = match &task.progress.status {
        DownloadStatus::Completed => format!(
            "100% · Saved {}",
            task.output_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".into())
        ),
        DownloadStatus::Failed(err) => format!("Error: {err}"),
        DownloadStatus::Cancelled => "Cancelled".to_string(),
        DownloadStatus::Paused => format!("{:.1}% · Paused", task.progress.percent),
        DownloadStatus::Queued => "Queued...".to_string(),
        DownloadStatus::FetchingMetadata => "Fetching metadata...".to_string(),
        DownloadStatus::PostProcessing => "100% · Post-processing (ffmpeg)...".to_string(),
        DownloadStatus::Downloading => {
            format!("{:.1}% · {} · ETA {}", task.progress.percent, speed, eta)
        }
    };

    let ratio = (f64::from(task.progress.percent) / 100.0).clamp(0.0, 1.0);
    let gauge = Gauge::default()
        .gauge_style(Style::default().fg(status_color).bg(Color::Rgb(15, 23, 42)))
        .ratio(ratio)
        .label(Span::styled(
            gauge_label,
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));

    // Indent gauge slightly so card hierarchy reads cleanly.
    let indented = Rect {
        x: card_rows[1].x + 2,
        y: card_rows[1].y,
        width: card_rows[1].width.saturating_sub(4),
        height: 1,
    };
    frame.render_widget(gauge, indented);
}

fn render_footer(frame: &mut Frame, app: &App, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let status_text = app.status_message.as_deref().unwrap_or("");
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            status_text,
            Style::default().fg(ACCENT),
        ))),
        rows[0],
    );

    let hints = if app.input_mode == InputMode::EditingUrl {
        vec![
            key_span("Enter"),
            desc_span(" Download  "),
            key_span("Esc"),
            desc_span(" Cancel input"),
        ]
    } else {
        vec![
            key_span("a"),
            desc_span(" Add URL  "),
            key_span("f"),
            desc_span(" Cycle format  "),
            key_span("p"),
            desc_span(" Pause/Resume  "),
            key_span("x"),
            desc_span(" Cancel/Remove  "),
            key_span("c"),
            desc_span(" Clear done  "),
            key_span("↑/↓"),
            desc_span(" Select  "),
            key_span("q"),
            desc_span(" Quit"),
        ]
    };

    frame.render_widget(Paragraph::new(Line::from(hints)), rows[1]);
}

fn key_span(label: &'static str) -> Span<'static> {
    Span::styled(
        format!(" {label} "),
        Style::default()
            .fg(Color::Black)
            .bg(MUTED)
            .add_modifier(Modifier::BOLD),
    )
}

fn desc_span(label: &'static str) -> Span<'static> {
    Span::styled(label, Style::default().fg(MUTED))
}

fn status_badge(status: &DownloadStatus) -> (&'static str, Color) {
    match status {
        DownloadStatus::Queued => ("QUEUED", WARNING),
        DownloadStatus::FetchingMetadata => ("INFO", ACCENT),
        DownloadStatus::Downloading => ("DOWNLOADING", ACCENT),
        DownloadStatus::PostProcessing => ("PROCESSING", PROCESSING),
        DownloadStatus::Paused => ("PAUSED", WARNING),
        DownloadStatus::Completed => ("DONE", SUCCESS),
        DownloadStatus::Failed(_) => ("FAILED", DANGER),
        DownloadStatus::Cancelled => ("CANCELLED", MUTED),
    }
}
