//! Firmware progress belongs to the runtime, independently of controller packs.

use std::time::{Duration, Instant};

use super::paint::{self, Canvas, Fonts};
use crate::tr;
use crate::update::Progress;

const TERMINAL_SHOWN: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Feedback {
    progress: Option<Progress>,
    terminal_since: Option<Instant>,
    dismissed: bool,
}

impl Feedback {
    pub fn observe(&mut self, progress: Option<Progress>, now: Instant) {
        let changed_job = match (&self.progress, &progress) {
            (Some(before), Some(after)) => {
                before.started_at != after.started_at || before.target_version != after.target_version
            }
            (None, Some(_)) => true,
            _ => false,
        };
        let changed_phase =
            self.progress.as_ref().map(|p| p.phase.as_str()) != progress.as_ref().map(|p| p.phase.as_str());
        if changed_job || changed_phase {
            self.dismissed = false;
            self.terminal_since = progress.as_ref().filter(|p| terminal(&p.phase)).map(|_| now);
        }
        if progress.is_none() {
            self.terminal_since = None;
        }
        self.progress = progress;
    }

    pub fn showing(&self, now: Instant) -> bool {
        if self.dismissed {
            return false;
        }
        match &self.progress {
            Some(p) if active(&p.phase) => true,
            Some(p) if terminal(&p.phase) => {
                self.terminal_since.is_some_and(|since| now.duration_since(since) < TERMINAL_SHOWN)
            }
            _ => false,
        }
    }

    pub fn dismiss(&mut self) {
        if self.progress.as_ref().is_some_and(|p| terminal(&p.phase)) {
            self.dismissed = true;
        }
    }

    pub fn render_key(&self, wall: u64) -> String {
        self.progress
            .as_ref()
            .map(|p| {
                format!(
                    "{} {} {:?} {:?} {} {:?} {}",
                    p.phase, p.bytes_received, p.total_bytes, p.download_percent, p.updated_at, p.detail, wall
                )
            })
            .unwrap_or_default()
    }

    pub fn render(&self, fonts: &Fonts, wall: u64) -> Option<Canvas> {
        let p = self.progress.as_ref()?;
        // A content pack cannot alter the meaning, contrast, or typography of
        // the firmware update screen, including when the active pack is invalid.
        Some(super::visual_pack::with_native_fallback(|| {
            paint::literal_colors(true, || {
                let mut canvas = paint::canvas([14, 20, 29]);
                let foreground = [243, 247, 252];
                let quiet = [160, 178, 198];
                let accent =
                    if matches!(p.phase.as_str(), "error" | "interrupted") { [255, 172, 145] } else { [118, 211, 225] };
                paint::text(&mut canvas, fonts.medium(), 31.0, 240.0, 83.0, "Thaw", 0.0, foreground);
                let title = match p.phase.as_str() {
                    "downloading" => tr!("update.downloading"),
                    "verifying" => tr!("update.verifying"),
                    "installing" => tr!("update.installing"),
                    "restarting" => tr!("update.restarting"),
                    "error" => tr!("update.error"),
                    "interrupted" => tr!("update.interrupted"),
                    "complete" => tr!("update.complete"),
                    _ => tr!("update.title"),
                };
                paint::text(&mut canvas, fonts.medium(), 28.0, 240.0, 144.0, title, 0.0, foreground);
                if let Some(version) = &p.target_version {
                    let version = paint::fit(fonts.regular(), 22.0, version, 0.0, 300.0);
                    paint::text(&mut canvas, fonts.regular(), 22.0, 240.0, 181.0, &version, 0.0, quiet);
                }
                if p.phase == "downloading" {
                    let fraction = p
                        .total_bytes
                        .filter(|n| *n > 0)
                        .map(|total| (p.bytes_received as f64 / total as f64).clamp(0.0, 1.0));
                    let label = match fraction {
                        Some(fraction) => format!("{:.1}%", (fraction * 1000.0).floor() / 10.0),
                        None => "—".into(),
                    };
                    paint::text(&mut canvas, fonts.digits(), 70.0, 240.0, 275.0, &label, 0.0, foreground);
                    paint::rounded(&mut canvas, 100.0, 303.0, 280.0, 12.0, 6.0, paint::colour([44, 62, 79]));
                    if let Some(fraction) = fraction {
                        let width = 280.0 * fraction as f32;
                        if width > 0.0 {
                            paint::rounded(&mut canvas, 100.0, 303.0, width, 12.0, 6.0, paint::colour(accent));
                        }
                    } else {
                        let x = 110.0 + (wall % 6) as f32 * 52.0;
                        paint::circle(&mut canvas, x, 309.0, 6.0, paint::colour(accent));
                    }
                    let received = human_bytes(p.bytes_received);
                    let bytes = match p.total_bytes.filter(|n| *n > 0) {
                        Some(total) => format!("{received} / {}", human_bytes(total)),
                        None => tr!("update.received", bytes = received),
                    };
                    paint::text(&mut canvas, fonts.regular(), 21.0, 240.0, 355.0, &bytes, 0.0, quiet);
                    let updated = if p.updated_at > 0 { p.updated_at } else { p.started_at };
                    let age = if updated > 0 { wall.saturating_sub(updated) } else { 0 };
                    let note = if age >= 10 { tr!("update.stalled", seconds = age) } else { String::new() };
                    if !note.is_empty() {
                        let note = paint::fit(fonts.regular(), 19.0, &note, 0.0, 330.0);
                        paint::text(&mut canvas, fonts.regular(), 19.0, 240.0, 391.0, &note, 0.0, accent);
                    }
                } else {
                    let mark = if terminal(&p.phase) {
                        if p.phase == "complete" {
                            "✓"
                        } else {
                            "!"
                        }
                    } else {
                        "…"
                    };
                    paint::text(&mut canvas, fonts.medium(), 68.0, 240.0, 276.0, mark, 0.0, accent);
                    if let Some(detail) = &p.detail {
                        let detail = detail.chars().filter(|c| !c.is_control()).take(180).collect::<String>();
                        let detail = paint::fit(fonts.regular(), 21.0, &detail, 0.0, 330.0);
                        paint::text(&mut canvas, fonts.regular(), 21.0, 240.0, 345.0, &detail, 0.0, quiet);
                    }
                }
                let footer = if terminal(&p.phase) { tr!("update.return") } else { tr!("update.controls_resume") };
                let footer = paint::fit(fonts.regular(), 18.0, footer, 0.0, 300.0);
                paint::text(&mut canvas, fonts.regular(), 18.0, 240.0, 428.0, &footer, 0.0, quiet);
                canvas
            })
        }))
    }
}

fn active(phase: &str) -> bool {
    matches!(phase, "downloading" | "verifying" | "installing" | "restarting")
}
fn terminal(phase: &str) -> bool {
    matches!(phase, "error" | "interrupted" | "complete")
}

fn human_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
