//! Interactive Tern Surface Protocol (`tern-sdk`) surfaces with plain-text fallback.

pub mod hub;
pub mod show;

use std::path::Path;
use std::process::{Command, Stdio};

use tern_sdk::ui::{self, Span};

/// Panes narrower than this column threshold stack master/detail and omit keycaps.
pub const NARROW_COLS: u32 = 90;

pub fn muted(text: impl Into<String>) -> Span {
    ui::span(text).style("muted")
}

pub fn mono(text: impl Into<String>) -> Span {
    ui::span(text).style("mono")
}

pub fn format_duration_ms(ms: i64) -> String {
    let total_secs = ms.max(0) / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn format_interval_days(days: u32) -> String {
    if days < 30 {
        format!("{days}d")
    } else if days < 365 {
        let months = f64::from(days) / 30.0;
        if (months - months.round()).abs() < 0.05 {
            format!("{}mo", months.round() as u32)
        } else {
            format!("{months:.1}mo")
        }
    } else {
        let years = f64::from(days) / 365.0;
        if (years - years.round()).abs() < 0.05 {
            format!("{}y", years.round() as u32)
        } else {
            format!("{years:.1}y")
        }
    }
}

pub fn truncate_chars(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{}…", collected.trim_end())
    } else {
        collected
    }
}

/// Expands leading `~/` against `$HOME` if present.
pub fn expand_tilde(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{home}/{rest}");
    }
    raw.to_owned()
}

/// Opens a file in Tern's native editor/preview (`tern open`), or a URL with the OS opener.
pub fn open_target_externally(target: &str) -> std::result::Result<(), String> {
    if target.contains("://") {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        Command::new(opener)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not open {target}: {e}"))?;
        return Ok(());
    }

    let expanded = expand_tilde(target);
    let path = Path::new(&expanded);
    let status = Command::new("tern")
        .arg("open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if status.is_ok() {
        return Ok(());
    }

    let fallback = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(fallback)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not open {}: {e}", path.display()))?;
    Ok(())
}

/// Responsive stylesheet for narrow phone panes in Tern mobile.
pub const HUB_STYLE: &str = "\
@media (max-width: 600px) {
  .sf-card[data-role='detail-top'] { position: sticky; top: 0; z-index: 2; background: var(--card) }
  .sf-card[data-role='detail-top'] > .sf-card-body > .sf { content-visibility: visible !important }
  [data-role='grade-row'] .sf-button { min-height: 44px }
}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations_intervals_and_truncation() {
        assert_eq!(format_duration_ms(0), "0:00");
        assert_eq!(format_duration_ms(65_000), "1:05");
        assert_eq!(format_duration_ms(3_661_000), "1:01:01");

        assert_eq!(format_interval_days(1), "1d");
        assert_eq!(format_interval_days(29), "29d");
        assert_eq!(format_interval_days(30), "1mo");
        assert_eq!(format_interval_days(45), "1.5mo");
        assert_eq!(format_interval_days(365), "1y");
        assert_eq!(format_interval_days(548), "1.5y");

        assert_eq!(truncate_chars("short", 10), "short");
        assert_eq!(truncate_chars("hello world", 5), "hello…");
    }
}
