//! Turns the heykerry watcher's `statusline.json` plus the current time into
//! an optional status line segment. Never panics on a bad file.

use crate::config::HeykerryConfig;
use crate::layout::{BOLD, RED, RESET, YELLOW};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// Seconds without a heartbeat before the watcher counts as down.
const DOWN_AFTER_SECS: f64 = 300.0;
/// An alert is shown for this many seconds after it arrived.
const ALERT_WINDOW_SECS: f64 = 300.0;
/// Longest piece of untrusted text that is printed.
const MAX_TEXT_CHARS: usize = 60;
/// The only `statusline.json` format version understood.
const SUPPORTED_VERSION: u64 = 1;

#[derive(Debug)]
pub struct Alert {
    pub at: f64,
    pub author: String,
    pub place: String,
}

/// Only `heartbeat` is required; every other field degrades on its own so one
/// bad optional field never hides the "down" state.
#[derive(Debug)]
pub struct Status {
    pub heartbeat: f64,
    pub last_poll_ok: Option<f64>,
    /// `0.0` when missing or unusable, which disables the "behind" check.
    pub interval: f64,
    pub problems: Vec<String>,
    pub last_alert: Option<Alert>,
}

fn finite(value: Option<&serde_json::Value>) -> Option<f64> {
    value
        .and_then(serde_json::Value::as_f64)
        .filter(|n| n.is_finite())
}

fn parse_alert(value: Option<&serde_json::Value>) -> Option<Alert> {
    let obj = value?.as_object()?;
    Some(Alert {
        at: finite(obj.get("at"))?,
        author: obj.get("author")?.as_str()?.to_string(),
        place: obj.get("where")?.as_str()?.to_string(),
    })
}

/// Builds a [`Status`] from a JSON object, or `None` without a numeric
/// `heartbeat`.
fn parse_status(value: &serde_json::Value) -> Option<Status> {
    Some(Status {
        heartbeat: finite(value.get("heartbeat"))?,
        last_poll_ok: finite(value.get("last_poll_ok")),
        interval: finite(value.get("interval"))
            .filter(|n| *n > 0.0)
            .unwrap_or(0.0),
        problems: value
            .get("problems")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        last_alert: parse_alert(value.get("last_alert")),
    })
}

/// Largest status file that is read; at or over this it counts as garbled.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// `O_NONBLOCK` on Linux and Android. Hard-coded because ferrisbar has no
/// `libc` dependency by design (CLAUDE.md allows only four runtime crates).
#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NONBLOCK: i32 = 0o4000;

/// `O_NONBLOCK` on macOS, iOS and the BSDs. Hard-coded for the same reason:
/// no `libc` dependency by design.
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
const O_NONBLOCK: i32 = 0x0004;

/// Opens `path` for reading without ever blocking, then requires the open
/// handle to be a regular file, so a FIFO swapped in after the caller's
/// pre-check cannot stall a render. On unix targets without a known
/// `O_NONBLOCK` value this is a plain open plus the handle check.
fn open_regular_file(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(all(
        unix,
        any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        )
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(O_NONBLOCK);
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "not a regular file",
        ))
    }
}

/// Reads and parses the status file.
///
/// A missing file is silent `(None, None)`; an unsupported or missing
/// `version`, an unreadable file, or a garbled one yields a diagnostic for the
/// caller to log.
pub fn read_status(path: &Path) -> (Option<Status>, Option<String>) {
    // Stat first: opening a FIFO for reading would block until a writer shows
    // up, so anything that is not a regular file is rejected before `open`.
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return (
                None,
                Some(format!("{} is not a regular file", path.display())),
            )
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return (None, None),
        Err(e) => {
            return (
                None,
                Some(format!("could not read {}: {e}", path.display())),
            )
        }
    }
    let mut content = String::new();
    let read = open_regular_file(path)
        .and_then(|file| file.take(MAX_FILE_BYTES).read_to_string(&mut content));
    match read {
        Ok(n) if (n as u64) < MAX_FILE_BYTES => {}
        Ok(_) => {
            return (
                None,
                Some(format!(
                    "{} is larger than {MAX_FILE_BYTES} bytes",
                    path.display()
                )),
            )
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return (None, None),
        Err(e) => {
            return (
                None,
                Some(format!("could not read {}: {e}", path.display())),
            )
        }
    }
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
    match value.get("version") {
        Some(v) if v.as_u64() == Some(SUPPORTED_VERSION) => {}
        Some(v) => {
            return (
                None,
                Some(format!(
                    "unsupported statusline.json version {v} in {}",
                    path.display()
                )),
            )
        }
        None => {
            return (
                None,
                Some(format!(
                    "unsupported statusline.json version (missing) in {}",
                    path.display()
                )),
            )
        }
    }
    parse_status(&value).map_or_else(
        || {
            (
                None,
                Some(format!(
                    "could not parse {}: missing or non-numeric heartbeat",
                    path.display()
                )),
            )
        },
        |status| (Some(status), None),
    )
}

/// Bidi overrides, zero-width and other invisible format characters that can
/// reorder or hide text in a terminal (matches the heykerry writer's `clean()`).
const fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{600}'..='\u{605}'
            | '\u{61C}'
            | '\u{6DD}'
            | '\u{70F}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202F}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

/// Combining marks that would stack onto whatever precedes the field.
const fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{300}'..='\u{36F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// Cleans untrusted text: whitespace controls become one collapsed space
/// (ends trimmed), other controls and invisible format characters are
/// dropped, leading combining marks are dropped, and the result is capped at
/// [`MAX_TEXT_CHARS`] characters.
fn sanitize(text: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut pending_space = false;
    for c in text.chars() {
        if is_invisible_format(c) {
            continue;
        }
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        if c.is_control() {
            continue;
        }
        let at_start = out.is_empty();
        if is_combining_mark(c) && (at_start || pending_space) {
            continue;
        }
        if count >= MAX_TEXT_CHARS {
            break;
        }
        if pending_space && !at_start {
            out.push(' ');
            count += 1;
            if count >= MAX_TEXT_CHARS {
                break;
            }
        }
        pending_space = false;
        out.push(c);
        count += 1;
    }
    // The cap can leave a space (from collapsed whitespace) at the end.
    out.truncate(out.trim_end().len());
    out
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
        let days = (secs / 86400.0).floor();
        if days > 999.0 {
            ">999d".to_string()
        } else {
            format!("{days:.0}d")
        }
    }
}

/// The first problem that still has text once sanitised.
fn first_problem(status: &Status) -> Option<String> {
    status
        .problems
        .iter()
        .map(|p| sanitize(p))
        .find(|p| !p.is_empty())
}

fn health_text(status: &Status, now: f64) -> Option<String> {
    let heartbeat_age = age(now, status.heartbeat);
    if heartbeat_age > DOWN_AFTER_SECS {
        // The writer records why it stopped (`stopped`, `crash:..`, `auth:..`)
        // before it stops heartbeating, so say so.
        let reason = first_problem(status).map_or_else(String::new, |p| format!("{p}, "));
        return Some(format!(
            "{RED}heykerry: down ({reason}last seen {} ago){RESET}",
            age_label(heartbeat_age)
        ));
    }
    let behind = status.interval > 0.0
        && status
            .last_poll_ok
            .is_some_and(|ok| age(now, ok) > 3.0 * status.interval);
    if status.problems.is_empty() && !behind {
        return None;
    }
    let reason = first_problem(status).unwrap_or_else(|| {
        if status.problems.is_empty() {
            "behind"
        } else {
            "problem"
        }
        .to_string()
    });
    Some(format!("{YELLOW}heykerry: {reason}{RESET}"))
}

/// Longest combined length of author, place and age before the fields are
/// shortened.
const MAX_ALERT_CHARS: usize = 120;
/// What `place` shrinks to first when the alert is too wide.
const SHRUNK_PLACE_CHARS: usize = 20;

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn alert_text(alert: &Alert, now: f64) -> Option<String> {
    let alert_age = age(now, alert.at);
    if alert_age > ALERT_WINDOW_SECS {
        return None;
    }
    let age = age_label(alert_age);
    let mut author = sanitize(&alert.author);
    let mut place = sanitize(&alert.place);
    let width = |a: &str, p: &str| a.chars().count() + p.chars().count() + age.chars().count();
    if width(&author, &place) > MAX_ALERT_CHARS {
        place = truncate_chars(&place, SHRUNK_PLACE_CHARS);
        let room = MAX_ALERT_CHARS.saturating_sub(place.chars().count() + age.chars().count());
        author = truncate_chars(&author, room);
    }
    Some(format!("{BOLD}★ {author} · {place} · {age}{RESET}"))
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
        // An unset, empty or relative HOME must not resolve against the cwd.
        let Some(home) = home.filter(|h| h.is_absolute()) else {
            return (None, None);
        };
        home.join(".local/state/heykerry/statusline.json")
    } else {
        let path = PathBuf::from(&cfg.path);
        if !path.is_absolute() {
            return (
                None,
                Some(format!(
                    "heykerry path must be absolute: {}",
                    path.display()
                )),
            );
        }
        path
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
    fn an_unsupported_or_missing_version_gives_a_diagnostic_and_no_line() {
        let dir = tempdir().unwrap();
        for v in [
            r#""version":2,"#,
            r#""version":1.0,"#,
            r#""version":"1","#,
            r#""version":null,"#,
            "",
        ] {
            let body = format!(r#"{{{v}"heartbeat":0}}"#);
            let path = write(dir.path(), &body);
            let (status, diag) = read_status(&path);
            assert!(status.is_none(), "{body}");
            let diag = diag.unwrap_or_else(|| panic!("no diagnostic for {body}"));
            assert!(diag.contains("version"), "{diag}");
        }
    }

    #[test]
    fn extra_invisible_characters_are_removed() {
        for c in [
            '\u{2028}',
            '\u{AD}',
            '\u{61C}',
            '\u{E0041}',
            '\u{FFF9}',
            '\u{180E}',
            '\u{206A}',
        ] {
            assert_eq!(sanitize(&format!("A{c}B")), "AB", "{c:?}");
        }
    }

    #[test]
    fn leading_combining_marks_are_dropped_but_later_ones_kept() {
        assert_eq!(sanitize("\u{301}\u{300}Alex"), "Alex");
        assert_eq!(sanitize("e\u{301}"), "e\u{301}");
        assert_eq!(sanitize("a \u{301}b"), "a b");
    }

    #[test]
    fn whitespace_controls_become_one_space() {
        assert_eq!(sanitize("Alex\nSmith"), "Alex Smith");
        assert_eq!(sanitize("\t Alex \r\n\t Smith \n"), "Alex Smith");
        assert_eq!(sanitize("A\x07B"), "AB");
    }

    #[test]
    fn the_alert_segment_is_capped_in_characters_not_columns() {
        let mut s = status();
        let long = "\u{4e2d}".repeat(60);
        s.last_alert = Some(Alert {
            at: NOW - 1.0,
            author: long.clone(),
            place: long,
        });
        let out = render(&s, NOW).unwrap();
        let bare = out.replace(BOLD, "").replace(RESET, "");
        assert!(bare.chars().count() <= 100, "{}", bare.chars().count());
        let author = "\u{4e2d}".repeat(60);
        assert!(bare.contains(&format!("{author} \u{b7} {}", "\u{4e2d}".repeat(20))));
        assert!(!bare.contains(&"\u{4e2d}".repeat(61)));
        assert!(bare.ends_with("1s"));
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

    #[test]
    fn an_alert_at_exactly_300_seconds_is_shown_and_301_is_hidden() {
        let mut s = status();
        s.last_alert = Some(alert(300.0, "Alex"));
        assert!(render(&s, NOW).unwrap().contains("Alex"));
        s.last_alert = Some(alert(301.0, "Alex"));
        assert_eq!(render(&s, NOW), None);
    }

    #[test]
    fn a_61_character_multibyte_author_truncates_to_60_without_panicking() {
        let mut s = status();
        s.last_alert = Some(alert(1.0, &"\u{e9}".repeat(61)));
        let out = render(&s, NOW).unwrap();
        assert!(out.contains(&"\u{e9}".repeat(60)));
        assert!(!out.contains(&"\u{e9}".repeat(61)));
    }

    #[test]
    fn bidi_and_zero_width_characters_are_removed() {
        let mut s = status();
        s.last_alert = Some(alert(1.0, "A\u{202E}le\u{200B}x\u{FEFF}\u{2066}"));
        let out = render(&s, NOW).unwrap();
        assert!(out.contains("Alex"));
        assert!(!out.contains('\u{202E}') && !out.contains('\u{200B}'));
    }

    #[test]
    fn huge_ages_are_capped() {
        assert_eq!(age_label(999.0 * 86400.0), "999d");
        assert_eq!(age_label(1000.0 * 86400.0), ">999d");
        let mut s = status();
        s.heartbeat = -1e300;
        let out = render(&s, NOW).unwrap();
        assert!(out.contains(">999d"));
        assert!(out.len() < 80);
    }

    #[test]
    fn a_non_positive_or_non_finite_interval_is_never_behind() {
        let mut s = status();
        s.last_poll_ok = Some(NOW - 5000.0);
        for interval in [0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
            s.interval = interval;
            assert_eq!(render(&s, NOW), None, "interval {interval}");
        }
    }

    #[test]
    fn a_directory_and_an_over_cap_file_give_a_diagnostic() {
        let dir = tempdir().unwrap();
        let (st, diag) = read_status(dir.path());
        assert!(st.is_none() && diag.is_some());

        let pad = " ".repeat(65 * 1024);
        let big = write(dir.path(), &format!("{GOOD}{pad}"));
        let (st, diag) = read_status(&big);
        assert!(st.is_none());
        assert!(diag.unwrap().contains("larger than"));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_gives_a_diagnostic_and_does_not_hang() {
        let dir = tempdir().unwrap();
        let fifo = dir.path().join("s.json");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("skipping: mkfifo unavailable");
            return;
        }
        let (st, diag) = within_five_seconds(move || read_status(&fifo));
        assert!(st.is_none());
        assert!(diag.unwrap().contains("not a regular file"));
    }

    #[test]
    fn an_empty_or_relative_home_is_treated_as_unset() {
        let cfg = HeykerryConfig {
            enabled: true,
            path: String::new(),
        };
        assert_eq!(line(&cfg, Some(Path::new("")), NOW), (None, None));
        assert_eq!(line(&cfg, Some(Path::new("rel")), NOW), (None, None));
    }

    #[test]
    fn a_non_absolute_path_gives_a_diagnostic_and_no_line() {
        for p in ["rel/s.json", "~/s.json"] {
            let cfg = HeykerryConfig {
                enabled: true,
                path: p.to_string(),
            };
            let (out, diag) = line(&cfg, Some(Path::new("/home/x")), NOW);
            assert_eq!(out, None);
            assert!(diag.unwrap().contains("must be absolute"), "{p}");
        }
    }

    fn parse(json: &str) -> Option<Status> {
        parse_status(&serde_json::from_str(json).unwrap())
    }

    #[test]
    fn a_null_author_still_shows_the_down_state() {
        let s = parse(
            r#"{"version":1,"heartbeat":0,"last_alert":{"at":1,"author":null,"where":"DM"}}"#,
        )
        .unwrap();
        assert!(s.last_alert.is_none());
        assert!(render(&s, NOW).unwrap().contains("heykerry: down"));
    }

    #[test]
    fn non_string_problems_are_skipped() {
        let s =
            parse(r#"{"version":1,"heartbeat":999999,"problems":[5,"unreachable",null]}"#).unwrap();
        assert_eq!(
            render(&s, NOW),
            Some(format!("{YELLOW}heykerry: unreachable{RESET}"))
        );
        let s = parse(r#"{"version":1,"heartbeat":999999,"problems":"x"}"#).unwrap();
        assert_eq!(s.problems, Vec::<String>::new());
    }

    #[test]
    fn a_wrong_typed_last_alert_shows_no_alert_but_still_the_health() {
        for alert in [
            "5",
            "null",
            "[]",
            r#"{"at":"x","author":"A","where":"DM"}"#,
            r#"{"at":1,"author":"A"}"#,
        ] {
            let json = format!(r#"{{"version":1,"heartbeat":0,"last_alert":{alert}}}"#);
            let s = parse(&json).unwrap();
            assert!(s.last_alert.is_none(), "{alert}");
            assert!(render(&s, NOW).unwrap().contains("down"), "{alert}");
        }
    }

    #[test]
    fn bad_optional_numbers_degrade_to_no_behind_check() {
        let s =
            parse(r#"{"version":1,"heartbeat":999999,"last_poll_ok":"x","interval":"y"}"#).unwrap();
        assert_eq!((s.last_poll_ok, s.interval), (None, 0.0));
        assert_eq!(render(&s, NOW), None);
        let s =
            parse(r#"{"version":1,"heartbeat":999999,"last_poll_ok":1,"interval":-5}"#).unwrap();
        assert_eq!(render(&s, NOW), None);
    }

    #[test]
    fn a_missing_or_string_heartbeat_gives_the_diagnostic() {
        let dir = tempdir().unwrap();
        for body in [
            r#"{"version":1}"#,
            r#"{"version":1,"heartbeat":"1"}"#,
            r#"{"version":1,"heartbeat":null}"#,
        ] {
            let (st, diag) = read_status(&write(dir.path(), body));
            assert!(st.is_none() && diag.is_some(), "{body}");
        }
    }

    #[test]
    fn empty_problems_are_skipped_and_never_shown_as_behind() {
        let mut s = status();
        s.problems = vec!["\u{200B}".to_string(), "real".to_string()];
        assert_eq!(
            render(&s, NOW),
            Some(format!("{YELLOW}heykerry: real{RESET}"))
        );
        s.problems = vec!["\x07".to_string()];
        assert_eq!(
            render(&s, NOW),
            Some(format!("{YELLOW}heykerry: problem{RESET}"))
        );
    }

    #[test]
    fn down_includes_the_writers_stop_reason() {
        for (problem, expect) in [
            ("stopped", "stopped"),
            ("auth:invalid_auth", "auth:invalid_auth"),
            ("crash:ValueError", "crash:ValueError"),
        ] {
            let mut s = status();
            s.heartbeat = NOW - 600.0;
            s.problems = vec![problem.to_string()];
            assert_eq!(
                render(&s, NOW),
                Some(format!(
                    "{RED}heykerry: down ({expect}, last seen 10m ago){RESET}"
                ))
            );
        }
    }

    #[test]
    fn down_with_only_empty_problems_keeps_the_plain_text() {
        let mut s = status();
        s.heartbeat = NOW - 600.0;
        s.problems = vec!["\u{200B}".to_string(), "\n".to_string()];
        assert_eq!(
            render(&s, NOW),
            Some(format!("{RED}heykerry: down (last seen 10m ago){RESET}"))
        );
    }

    #[test]
    fn down_with_a_reason_still_precedes_the_alert() {
        let mut s = status();
        s.heartbeat = NOW - 600.0;
        s.problems = vec!["stopped".to_string()];
        s.last_alert = Some(alert(120.0, "Alex Smith"));
        assert_eq!(
            render(&s, NOW),
            Some(format!(
                "{RED}heykerry: down (stopped, last seen 10m ago){RESET} │ {BOLD}★ Alex Smith · DM · 2m{RESET}"
            ))
        );
    }

    #[test]
    fn sanitize_has_no_trailing_space_at_the_cap() {
        let text = format!("{} b", "a".repeat(59));
        let out = sanitize(&text);
        assert_eq!(out, "a".repeat(59));
    }

    /// Runs `f` on a thread and fails the test, rather than hanging the suite,
    /// if it has not finished within five seconds.
    #[cfg(unix)]
    fn within_five_seconds<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("call blocked: a FIFO must never stall the render")
    }

    #[cfg(unix)]
    fn make_fifo(path: &Path) -> bool {
        std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .is_ok_and(|s| s.success())
    }

    #[cfg(unix)]
    #[test]
    fn opening_a_swapped_in_fifo_neither_blocks_nor_succeeds() {
        // The seam: `open_regular_file` is what runs after the stat check, so
        // calling it on a FIFO simulates the swap in that window.
        let dir = tempdir().unwrap();
        let fifo = dir.path().join("s.json");
        if !make_fifo(&fifo) {
            eprintln!("skipping: mkfifo unavailable");
            return;
        }
        let result = within_five_seconds(move || open_regular_file(&fifo).map(|_| ()));
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("not a regular file"));
    }

    #[cfg(unix)]
    #[test]
    fn a_regular_file_still_opens_and_reads_through_the_seam() {
        let dir = tempdir().unwrap();
        let path = write(dir.path(), GOOD);
        let mut content = String::new();
        open_regular_file(&path)
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        assert_eq!(content, GOOD);
    }
}
