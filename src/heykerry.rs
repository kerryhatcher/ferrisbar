//! Turns the heykerry watcher's `statusline.json` plus the current time into
//! an optional status line segment. Never panics on a bad file.

use crate::config::HeykerryConfig;
use crate::layout::{BOLD, RED, RESET, YELLOW};
use serde::Deserialize;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Seconds without a heartbeat before the watcher counts as down.
const DOWN_AFTER_SECS: f64 = 300.0;
/// An alert is shown for this many seconds after it arrived.
const ALERT_WINDOW_SECS: f64 = 300.0;
/// Longest piece of untrusted text that is printed.
const MAX_TEXT_CHARS: usize = 60;
/// The only `statusline.json` format version understood.
const SUPPORTED_VERSION: u64 = 1;

#[derive(Debug, Deserialize)]
pub struct Alert {
    pub at: f64,
    pub author: String,
    #[serde(rename = "where")]
    pub place: String,
    pub kind: String,
}

#[derive(Debug, Deserialize)]
pub struct Status {
    pub heartbeat: f64,
    pub last_poll_ok: Option<f64>,
    pub interval: f64,
    pub problems: Vec<String>,
    pub last_alert: Option<Alert>,
}

/// Reads and parses the status file.
///
/// A missing file and an unknown `version` are silent `(None, None)`; an
/// unreadable or garbled file yields a diagnostic for the caller to log.
pub fn read_status(path: &Path) -> (Option<Status>, Option<String>) {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == ErrorKind::NotFound => return (None, None),
        Err(e) => {
            return (
                None,
                Some(format!("could not read {}: {e}", path.display())),
            )
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&content) {
        Ok(value) => value,
        Err(e) => {
            return (
                None,
                Some(format!("could not parse {}: {e}", path.display())),
            )
        }
    };
    if !value.is_object() {
        return (
            None,
            Some(format!("{} is not a JSON object", path.display())),
        );
    }
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(SUPPORTED_VERSION) {
        return (None, None);
    }
    match serde_json::from_value::<Status>(value) {
        Ok(status) => (Some(status), None),
        Err(e) => (
            None,
            Some(format!("could not parse {}: {e}", path.display())),
        ),
    }
}

/// Strips control characters (including escape sequences' ESC) from
/// untrusted text, then caps it at [`MAX_TEXT_CHARS`] characters.
fn sanitize(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT_CHARS)
        .collect()
}

/// Seconds since `then`, clamped so a clock that stepped back reads as 0.
fn age(now: f64, then: f64) -> f64 {
    (now - then).max(0.0)
}

fn age_label(secs: f64) -> String {
    let secs = secs.floor();
    if secs < 60.0 {
        format!("{secs:.0}s")
    } else if secs < 3600.0 {
        format!("{:.0}m", (secs / 60.0).floor())
    } else if secs < 86400.0 {
        format!("{:.0}h", (secs / 3600.0).floor())
    } else {
        format!("{:.0}d", (secs / 86400.0).floor())
    }
}

fn health_text(status: &Status, now: f64) -> Option<String> {
    let heartbeat_age = age(now, status.heartbeat);
    if heartbeat_age > DOWN_AFTER_SECS {
        return Some(format!(
            "{RED}heykerry: down (last seen {} ago){RESET}",
            age_label(heartbeat_age)
        ));
    }
    let behind = status
        .last_poll_ok
        .is_some_and(|ok| age(now, ok) > 3.0 * status.interval);
    if status.problems.is_empty() && !behind {
        return None;
    }
    let reason = status
        .problems
        .first()
        .map(|p| sanitize(p))
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "behind".to_string());
    Some(format!("{YELLOW}heykerry: {reason}{RESET}"))
}

fn alert_text(alert: &Alert, now: f64) -> Option<String> {
    let alert_age = age(now, alert.at);
    if alert_age > ALERT_WINDOW_SECS {
        return None;
    }
    Some(format!(
        "{BOLD}★ {} · {} · {}{RESET}",
        sanitize(&alert.author),
        sanitize(&alert.place),
        age_label(alert_age)
    ))
}

/// Builds the status segment for `now`, or `None` when there is nothing to
/// show. Health text comes first, then a recent alert.
pub fn render(status: &Status, now: f64) -> Option<String> {
    let pieces: Vec<String> = health_text(status, now)
        .into_iter()
        .chain(
            status
                .last_alert
                .as_ref()
                .and_then(|alert| alert_text(alert, now)),
        )
        .collect();
    if pieces.is_empty() {
        None
    } else {
        Some(pieces.join(" │ "))
    }
}

/// Reads the configured status file and renders it, returning the segment and
/// any diagnostic. Does nothing, not even touching the file, when disabled.
pub fn line(
    cfg: &HeykerryConfig,
    home: Option<&Path>,
    now: f64,
) -> (Option<String>, Option<String>) {
    if !cfg.enabled {
        return (None, None);
    }
    let path = if cfg.path.is_empty() {
        let Some(home) = home else {
            return (None, None);
        };
        home.join(".local/state/heykerry/statusline.json")
    } else {
        PathBuf::from(&cfg.path)
    };
    let (status, diagnostic) = read_status(&path);
    (status.and_then(|s| render(&s, now)), diagnostic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const NOW: f64 = 1_000_000.0;

    fn status() -> Status {
        Status {
            heartbeat: NOW - 10.0,
            last_poll_ok: Some(NOW - 10.0),
            interval: 300.0,
            problems: vec![],
            last_alert: None,
        }
    }

    fn alert(age: f64, author: &str) -> Alert {
        Alert {
            at: NOW - age,
            author: author.to_string(),
            place: "DM".to_string(),
            kind: "dm".to_string(),
        }
    }

    #[test]
    fn healthy_with_no_recent_alert_renders_nothing() {
        assert_eq!(render(&status(), NOW), None);
    }

    #[test]
    fn down_when_the_heartbeat_is_older_than_300_seconds() {
        let mut s = status();
        s.heartbeat = NOW - 720.0;
        assert_eq!(
            render(&s, NOW),
            Some(format!("{RED}heykerry: down (last seen 12m ago){RESET}"))
        );
        s.heartbeat = NOW - 300.0;
        assert_eq!(render(&s, NOW), None);
        s.heartbeat = NOW - 301.0;
        assert!(render(&s, NOW).unwrap().contains("down"));
    }

    #[test]
    fn degraded_shows_the_first_problem() {
        let mut s = status();
        s.problems = vec!["unreachable".to_string(), "other".to_string()];
        assert_eq!(
            render(&s, NOW),
            Some(format!("{YELLOW}heykerry: unreachable{RESET}"))
        );
    }

    #[test]
    fn degraded_when_last_poll_is_older_than_three_intervals_shows_behind() {
        let mut s = status();
        s.last_poll_ok = Some(NOW - 1001.0);
        s.heartbeat = NOW - 5.0;
        assert_eq!(
            render(&s, NOW),
            Some(format!("{YELLOW}heykerry: behind{RESET}"))
        );
        s.last_poll_ok = Some(NOW - 900.0);
        assert_eq!(render(&s, NOW), None);
        s.last_poll_ok = None;
        assert_eq!(render(&s, NOW), None);
    }

    #[test]
    fn recent_alert_renders_author_place_and_age() {
        let mut s = status();
        s.last_alert = Some(alert(120.0, "Alex Smith"));
        assert_eq!(
            render(&s, NOW),
            Some(format!("{BOLD}★ Alex Smith · DM · 2m{RESET}"))
        );
        s.last_alert = Some(alert(299.0, "Alex Smith"));
        assert!(render(&s, NOW).is_some());
        s.last_alert = Some(alert(301.0, "Alex Smith"));
        assert_eq!(render(&s, NOW), None);
    }

    #[test]
    fn a_down_state_comes_before_the_alert() {
        let mut s = status();
        s.heartbeat = NOW - 720.0;
        s.last_alert = Some(alert(120.0, "Alex Smith"));
        let out = render(&s, NOW).unwrap();
        assert_eq!(
            out,
            format!(
                "{RED}heykerry: down (last seen 12m ago){RESET} │ {BOLD}★ Alex Smith · DM · 2m{RESET}"
            )
        );
    }

    #[test]
    fn a_future_heartbeat_or_alert_counts_as_age_zero() {
        let mut s = status();
        s.heartbeat = NOW + 5000.0;
        s.last_alert = Some(alert(-5000.0, "Alex"));
        assert_eq!(
            render(&s, NOW),
            Some(format!("{BOLD}★ Alex · DM · 0s{RESET}"))
        );
    }

    #[test]
    fn age_labels_use_s_m_h_d() {
        assert_eq!(age_label(59.0), "59s");
        assert_eq!(age_label(60.0), "1m");
        assert_eq!(age_label(3599.0), "59m");
        assert_eq!(age_label(3600.0), "1h");
        assert_eq!(age_label(86399.0), "23h");
        assert_eq!(age_label(86400.0), "1d");
    }

    #[test]
    fn terminal_escapes_and_control_characters_in_the_author_are_removed() {
        let mut s = status();
        s.last_alert = Some(alert(1.0, "\x1b[31mAl\x07ex"));
        let out = render(&s, NOW).unwrap();
        let bare = out.replace(BOLD, "").replace(RESET, "");
        assert!(!bare.contains('\x1b'));
        assert!(!bare.contains('\x07'));
        assert!(out.contains("[31mAlex"));
    }

    #[test]
    fn control_characters_in_a_problem_are_removed() {
        let mut s = status();
        s.problems = vec!["bad\x1b]0;x\x07\n".to_string()];
        let out = render(&s, NOW).unwrap();
        let bare = out.replace(YELLOW, "").replace(RESET, "");
        assert!(!bare.chars().any(char::is_control));
    }

    #[test]
    fn a_very_long_author_is_truncated_to_60_characters() {
        let mut s = status();
        s.last_alert = Some(alert(1.0, &"a".repeat(200)));
        let out = render(&s, NOW).unwrap();
        assert!(out.contains(&"a".repeat(60)));
        assert!(!out.contains(&"a".repeat(61)));
    }

    fn write(dir: &Path, contents: &str) -> PathBuf {
        let path = dir.join("statusline.json");
        fs::write(&path, contents).unwrap();
        path
    }

    const GOOD: &str = r#"{"version":1,"heartbeat":999990.0,"last_poll_ok":null,"interval":300.0,"notifier":null,"problems":["unreachable"],"last_alert":{"at":999900.0,"author":"Alex","where":"DM","kind":"dm"}}"#;

    #[test]
    fn a_valid_file_is_read_and_rendered() {
        let dir = tempdir().unwrap();
        let path = write(dir.path(), GOOD);
        let (status, diag) = read_status(&path);
        assert_eq!(diag, None);
        let out = render(&status.unwrap(), NOW).unwrap();
        assert!(out.contains("heykerry: unreachable"));
        assert!(out.contains("★ Alex · DM · 1m"));
    }

    #[test]
    fn missing_file_is_silent() {
        let dir = tempdir().unwrap();
        let (status, diag) = read_status(&dir.path().join("nope.json"));
        assert!(status.is_none());
        assert_eq!(diag, None);
    }

    #[test]
    fn garbage_empty_and_wrong_typed_json_give_a_diagnostic_and_no_line() {
        let dir = tempdir().unwrap();
        for body in [
            "not json",
            "",
            "[]",
            r#"{"version":1,"heartbeat":"soon","interval":1,"problems":[]}"#,
            r#"{"version":1}"#,
        ] {
            let path = write(dir.path(), body);
            let (status, diag) = read_status(&path);
            assert!(status.is_none(), "{body}");
            assert!(diag.is_some(), "{body}");
        }
    }

    #[test]
    fn an_unknown_version_is_silent() {
        let dir = tempdir().unwrap();
        let path = write(dir.path(), r#"{"version":2,"anything":true}"#);
        assert_eq!(read_status(&path).1, None);
        assert!(read_status(&path).0.is_none());
    }

    #[test]
    fn disabled_config_never_reads_the_file() {
        let dir = tempdir().unwrap();
        let path = write(dir.path(), "not json");
        let cfg = HeykerryConfig {
            enabled: false,
            path: path.to_string_lossy().into_owned(),
        };
        assert_eq!(line(&cfg, Some(dir.path()), NOW), (None, None));
    }

    #[test]
    fn an_empty_path_resolves_under_home() {
        let home = tempdir().unwrap();
        let state = home.path().join(".local/state/heykerry");
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("statusline.json"), GOOD).unwrap();
        let cfg = HeykerryConfig {
            enabled: true,
            path: String::new(),
        };
        let (out, diag) = line(&cfg, Some(home.path()), NOW);
        assert_eq!(diag, None);
        assert!(out.unwrap().contains("heykerry: unreachable"));
        assert_eq!(line(&cfg, None, NOW), (None, None));
    }
}
