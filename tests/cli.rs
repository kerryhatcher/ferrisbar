use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The config directory under `home`, matching `paths.rs`'s platform
/// resolution. Tests must use this instead of hardcoding `.config/ferrisbar`
/// or `Library/Application Support/ferrisbar`, because the binary resolves
/// differently on each OS and the test's `HOME` is a tempdir.
fn config_dir(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library")
            .join("Application Support")
            .join("ferrisbar")
    }
    #[cfg(windows)]
    {
        home.join("ferrisbar")
    }
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    {
        home.join(".config").join("ferrisbar")
    }
}

/// The data directory under `home`, matching `paths.rs`'s platform
/// resolution. On macOS this is the same as `config_dir`.
fn data_dir(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library")
            .join("Application Support")
            .join("ferrisbar")
    }
    #[cfg(windows)]
    {
        home.join("ferrisbar")
    }
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    {
        home.join(".local").join("share").join("ferrisbar")
    }
}

/// The log file path under `home`.
fn log_file(home: &Path) -> PathBuf {
    data_dir(home).join("logs").join("ferrisbar.jsonl")
}

/// A path's `Display` form, escaped for embedding in a JSON or TOML
/// double-quoted string literal (both treat a lone `\` as the start of an
/// escape sequence, so it must become `\\`). A Windows tempdir path
/// contains backslashes and Unix paths never do, so this is a no-op there —
/// but skipping it on Windows produces a string the JSON/TOML parser
/// rejects outright, which one test discovered by rendering nothing at all.
fn escape_for_string_literal(path: &Path) -> String {
    path.display().to_string().replace('\\', "\\\\")
}

/// Env vars whose presence in the developer's real shell could route a
/// spawned child into real state instead of a tempdir. `FERRISBAR_LOG_PATH`
/// and `FERRISBAR_LOG_LEVEL` beat the config file outright (`src/main.rs`),
/// so an exported one of these would send the suite's logging to a real
/// path, or suppress the warn record some tests assert on.
///
/// This is the single source of truth for that list — do not inline a
/// second copy of it, since a second copy is exactly what drifted before
/// (the concurrency test and `stdout_is_identical_with_and_without_a_config_file`
/// each grew their own, slightly different, set of removals).
const OVERRIDABLE_ENV_VARS: &[&str] = &[
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
    "FERRISBAR_LOG_PATH",
    "FERRISBAR_LOG_LEVEL",
    "FERRISBAR_COST_TTL_SECONDS",
    "FERRISBAR_CAPTURE_PAYLOAD",
];

/// A `Command` rooted at `home` for `HOME`/`APPDATA`/`LOCALAPPDATA`, with
/// every var in `OVERRIDABLE_ENV_VARS` removed. Used by `isolated()` and by
/// the handful of tests that need a second (or Nth) process sharing an
/// already-created home directory.
///
/// `FERRISBAR_COST_TTL_SECONDS=0` disables the daily-cost background
/// refresh by default: nearly every test here is unrelated to the cost
/// feature, and a spawned detached process per render is both slow and a
/// source of cross-run nondeterminism (see
/// `stdout_is_identical_with_and_without_a_config_file`). Tests that
/// exercise the cost feature itself override this var back off explicitly.
fn command_with_home(home: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ferrisbar"));
    cmd.env("HOME", home)
        .env("APPDATA", home)
        .env("LOCALAPPDATA", home);
    for var in OVERRIDABLE_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd.env("FERRISBAR_COST_TTL_SECONDS", "0");
    cmd
}

/// Most tests in this file should get their `Command` from here. The
/// exceptions are tests that deliberately construct their own `Command`
/// because they need an env shape this helper cannot produce — most often,
/// an unresolvable `HOME` (see `an_unresolvable_home_still_renders` and
/// `no_stray_directory_is_created_when_home_is_unset`). Those tests must
/// still remove every var in `OVERRIDABLE_ENV_VARS` themselves.
///
/// The returned `TempDir` must be bound to a named variable (`_home`, not
/// bare `_`) for the duration of the test; bare `_` drops it immediately,
/// deleting the directory before the child process runs.
fn isolated() -> (std::process::Command, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let cmd = command_with_home(home.path());
    (cmd, home)
}

fn run_with_env(payload: &str, envs: &[(&str, &str)]) -> String {
    let (mut cmd, _home) = isolated();
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("failed to spawn ferrisbar");
    child
        .stdin
        .take()
        .expect("child stdin handle")
        .write_all(payload.as_bytes())
        .expect("failed to write to child stdin");
    let output = child.wait_with_output().expect("failed to wait on child");
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn minimal_payload_shows_model_and_dirname_only() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"session_id":"sess1"}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(out, "\x1b[2mmyproject\x1b[0m │ \x1b[2mSonnet\x1b[0m");
}

#[test]
fn effort_level_is_appended_to_the_model_name() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"effort":{"level":"medium"}}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(
        out,
        "\x1b[2mmyproject\x1b[0m │ \x1b[2mSonnet - Medium\x1b[0m"
    );
}

#[test]
fn wrong_typed_effort_leaves_the_model_name_unchanged() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"effort":"not an object"}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(out, "\x1b[2mmyproject\x1b[0m │ \x1b[2mSonnet\x1b[0m");
}

#[test]
fn capture_payload_env_writes_the_raw_stdin_to_the_named_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("captured.json");
    let payload =
        r#"{"model":{"display_name":"Sonnet"},"rate_limits":{"seven_day":{"used_percentage":81}}}"#;
    run_with_env(
        payload,
        &[("FERRISBAR_CAPTURE_PAYLOAD", target.to_str().unwrap())],
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), payload);
}

#[test]
fn capture_payload_to_an_unwritable_path_still_renders() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("no-such-dir").join("p.json");
    let out = run_with_env(
        r#"{"model":{"display_name":"Sonnet"}}"#,
        &[("FERRISBAR_CAPTURE_PAYLOAD", bad.to_str().unwrap())],
    );
    assert!(out.contains("Sonnet"));
}

#[test]
fn invalid_json_produces_empty_output() {
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        "not json",
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(out, "");
}

#[test]
fn missing_model_defaults_to_claude() {
    let payload = r#"{"workspace":{"current_dir":"/tmp/myproject"}}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(out, "\x1b[2mmyproject\x1b[0m │ \x1b[2mClaude\x1b[0m");
}

#[test]
fn context_bar_rendered_when_context_window_present() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"context_window":{"remaining_percentage":100.0,"total_tokens":1000000}}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(
        out,
        "\x1b[2mmyproject\x1b[0m │ \x1b[2mSonnet\x1b[0m \x1b[2m│\x1b[0m \x1b[32m░░░░░░░░░░ 0%\x1b[0m"
    );
}

#[test]
fn git_branch_rendered_after_the_folder_name() {
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(repo.path().join(".git")).unwrap();
    std::fs::write(
        repo.path().join(".git").join("HEAD"),
        "ref: refs/heads/main\n",
    )
    .unwrap();
    let project_dir = repo.path().join("myproject");
    std::fs::create_dir_all(&project_dir).unwrap();

    let payload = format!(
        r#"{{"model":{{"display_name":"Sonnet"}},"workspace":{{"current_dir":"{}"}}}}"#,
        escape_for_string_literal(&project_dir)
    );
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        &payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(
        out,
        "\x1b[2mmyproject\x1b[0m │ \x1b[2mmain\x1b[0m │ \x1b[2mSonnet\x1b[0m"
    );
}

#[test]
fn no_git_branch_segment_outside_a_repo() {
    let payload =
        r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"}}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(out, "\x1b[2mmyproject\x1b[0m │ \x1b[2mSonnet\x1b[0m");
}

#[test]
fn session_cost_rendered_next_to_context_bar() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"context_window":{"remaining_percentage":100.0,"total_tokens":1000000},"cost":{"total_cost_usd":0.4213}}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(
        out,
        "\x1b[2mmyproject\x1b[0m │ \x1b[2mSonnet\x1b[0m \x1b[2m│\x1b[0m \x1b[32m░░░░░░░░░░ 0%\x1b[0m \x1b[2m│\x1b[0m \x1b[2m$0.42\x1b[0m"
    );
}

#[test]
fn session_cost_omitted_when_no_context_window() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"cost":{"total_cost_usd":0.42}}"#;
    let empty_todos = tempfile::tempdir().unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert!(
        !out.contains('$'),
        "no context bar means nothing to attach the cost chip to"
    );
}

#[test]
fn session_cost_omitted_when_show_session_disabled_in_config() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"context_window":{"remaining_percentage":100.0,"total_tokens":1000000},"cost":{"total_cost_usd":0.42}}"#;
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "[cost]\nshow_session = false\n").unwrap();

    let (out, ok) = run(&mut cmd, payload);

    assert!(ok);
    assert!(!out.contains('$'));
}

#[test]
fn active_todo_shown_in_bold() {
    let payload = r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/myproject"},"session_id":"sess42"}"#;
    let todos_root = tempfile::tempdir().unwrap();
    let todos_dir = todos_root.path().join("todos");
    fs::create_dir_all(&todos_dir).unwrap();
    let mut file = File::create(todos_dir.join("sess42-agent-1.json")).unwrap();
    file.write_all(br#"[{"status":"in_progress","activeForm":"Fixing bug"}]"#)
        .unwrap();
    let out = run_with_env(
        payload,
        &[("CLAUDE_CONFIG_DIR", todos_root.path().to_str().unwrap())],
    );
    assert_eq!(
        out,
        "\x1b[2mmyproject\x1b[0m │ \x1b[1mFixing bug\x1b[0m │ \x1b[2mSonnet\x1b[0m"
    );
}

#[test]
fn drains_large_stdin_payload() {
    // Regression coverage for the stdin-drain behavior asserted in the v1
    // hello-world tests (see 08b6841): a large, invalid-JSON payload must
    // still be fully read without the process hanging or erroring, yielding
    // the same "invalid JSON" empty-output result as a small malformed body.
    let empty_todos = tempfile::tempdir().unwrap();
    let payload = "x".repeat(1024 * 1024);
    let out = run_with_env(
        &payload,
        &[("CLAUDE_CONFIG_DIR", empty_todos.path().to_str().unwrap())],
    );
    assert_eq!(out, "");
}

fn run_command(args: &[&str], envs: &[(&str, &str)], cwd: Option<&Path>) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    run_command_with_home(home.path(), args, envs, cwd)
}

/// Like `run_command`, but rooted at a caller-supplied `home` instead of a
/// fresh one — for tests that need the spawned process's `HOME`/`APPDATA`/
/// `LOCALAPPDATA` to all resolve into a home directory another process (or
/// an earlier step in this same test) already wrote state into.
///
/// This matters beyond convenience: `command_with_home` points
/// `HOME`/`APPDATA`/`LOCALAPPDATA` all at the same path, but `run_command`
/// only ever applied whatever the caller passed via `envs` on top of its own
/// fresh `isolated()` home. A caller that only overrode `HOME` (the pattern
/// this replaces) left `APPDATA`/`LOCALAPPDATA` pointed at that unrelated
/// fresh tempdir — invisible on Unix, where `paths.rs`'s `base_vars()` never
/// consults them, but on Windows it resolves the data dir from `APPDATA`/
/// `LOCALAPPDATA` instead, so the spawned process would open a different,
/// empty data dir than the one the test actually populated.
fn run_command_with_home(
    home: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    cwd: Option<&Path>,
) -> std::process::Output {
    let mut cmd = command_with_home(home);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().expect("failed to spawn ferrisbar");
    drop(child.stdin.take());
    child.wait_with_output().expect("failed to wait on child")
}

#[test]
fn setup_writes_user_level_settings_file() {
    let home = tempfile::tempdir().unwrap();
    let output = run_command(&["setup"], &[("HOME", home.path().to_str().unwrap())], None);

    assert!(output.status.success());
    let settings_path = home.path().join(".claude").join("settings.json");
    let contents = fs::read_to_string(&settings_path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&contents).unwrap();
    assert_eq!(value["statusLine"]["type"], "command");
    assert_eq!(
        value["statusLine"]["command"].as_str().unwrap(),
        env!("CARGO_BIN_EXE_ferrisbar")
    );
}

#[test]
fn setup_project_writes_local_settings_file() {
    let project_dir = tempfile::tempdir().unwrap();
    let output = run_command(&["setup", "--project"], &[], Some(project_dir.path()));

    assert!(output.status.success());
    let settings_path = project_dir
        .path()
        .join(".claude")
        .join("settings.local.json");
    let contents = fs::read_to_string(&settings_path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&contents).unwrap();
    assert_eq!(
        value["statusLine"]["command"].as_str().unwrap(),
        env!("CARGO_BIN_EXE_ferrisbar")
    );
}

#[test]
fn unknown_subcommand_exits_nonzero_without_hanging() {
    let output = run_command(&["badsubcommand"], &[], None);

    assert!(!output.status.success());
    assert_ne!(output.stderr.len(), 0);
}

// The three `#[cfg(feature = "analytics")]` tests below exercise the
// `report` subcommand end to end: a fake git repo with an `origin` remote,
// a fake Claude-Code transcript whose `cwd` points into that repo, real
// ingestion via `--internal-refresh-daily-cost` against the real redb
// store, then `ferrisbar report` reading it back. `env!("CARGO_BIN_EXE_ferrisbar")`
// is built with whatever features the surrounding `cargo test` invocation
// used, so these only run meaningfully — and only compile in the ingestion
// path they need — under `cargo test --features analytics` (see the
// `just test-analytics` recipe). Under a plain `cargo test` this whole
// block is compiled out by `#[cfg]` and skipped, not failed; the fourth
// test below, `report_without_the_analytics_feature_exits_nonzero`, is
// gated the opposite way (`#[cfg(not(feature = "analytics"))]`) because it
// checks the *other* build's behavior (that `report` exits nonzero when
// the feature is off).

#[cfg(feature = "analytics")]
fn write_git_remote(repo_root: &Path, url: &str) {
    let git_dir = repo_root.join(".git");
    fs::create_dir_all(&git_dir).unwrap();
    fs::write(
        git_dir.join("config"),
        format!("[remote \"origin\"]\n\turl = {url}\n"),
    )
    .unwrap();
}

#[cfg(feature = "analytics")]
fn write_analytics_config(home: &Path) {
    let dir = config_dir(home);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("config.toml"), "[analytics]\nenabled = true\n").unwrap();
}

#[cfg(feature = "analytics")]
#[test]
fn report_reflects_usage_ingested_by_the_background_refresh() {
    let (mut cmd, home) = isolated();
    write_analytics_config(home.path());

    let repo = tempfile::tempdir().unwrap();
    write_git_remote(repo.path(), "https://github.com/kerryhatcher/ferrisbar.git");

    let claude_config = tempfile::tempdir().unwrap();
    let transcripts = claude_config.path().join("projects").join("proj");
    fs::create_dir_all(&transcripts).unwrap();
    let today = today_utc_date();
    fs::write(
        transcripts.join("a.jsonl"),
        format!(
            r#"{{"cwd":"{}","timestamp":"{today}T10:00:00Z","requestId":"req_1","message":{{"model":"claude-sonnet-5","id":"msg_1","usage":{{"input_tokens":1000000}}}}}}"#,
            escape_for_string_literal(repo.path())
        ),
    )
    .unwrap();

    cmd.env("CLAUDE_CONFIG_DIR", claude_config.path().to_str().unwrap())
        .env_remove("FERRISBAR_COST_TTL_SECONDS") // this test needs the real ingestion path, not the disabled default
        .args(["--internal-refresh-daily-cost"]);
    let refresh_output = cmd
        .output()
        .expect("failed to run --internal-refresh-daily-cost");
    assert!(refresh_output.status.success());

    let report_output = run_command_with_home(
        home.path(),
        &["report", "--all", "--format", "json"],
        &[("CLAUDE_CONFIG_DIR", claude_config.path().to_str().unwrap())],
        None,
    );
    assert!(report_output.status.success());
    let stdout = String::from_utf8_lossy(&report_output.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let rows = parsed.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["repo"], "remote:github.com/kerryhatcher/ferrisbar");
    // sonnet-5 input rate is $2/Mtok; 1M input tokens = $2.
    assert!((rows[0]["cost_usd"].as_f64().unwrap() - 2.0).abs() < 1e-9);
}

#[cfg(feature = "analytics")]
#[test]
fn report_defaults_to_the_repo_resolved_from_cwd() {
    let (mut cmd, home) = isolated();
    write_analytics_config(home.path());

    let repo = tempfile::tempdir().unwrap();
    write_git_remote(repo.path(), "https://github.com/someone/example.git");

    let claude_config = tempfile::tempdir().unwrap();
    let transcripts = claude_config.path().join("projects").join("proj");
    fs::create_dir_all(&transcripts).unwrap();
    let today = today_utc_date();
    fs::write(
        transcripts.join("a.jsonl"),
        format!(
            r#"{{"cwd":"{}","timestamp":"{today}T10:00:00Z","requestId":"req_1","message":{{"model":"claude-sonnet-5","id":"msg_1","usage":{{"input_tokens":1000000}}}}}}"#,
            escape_for_string_literal(repo.path())
        ),
    )
    .unwrap();

    cmd.env("CLAUDE_CONFIG_DIR", claude_config.path().to_str().unwrap())
        .env_remove("FERRISBAR_COST_TTL_SECONDS")
        .args(["--internal-refresh-daily-cost"]);
    assert!(cmd.output().unwrap().status.success());

    // Run `report` with cwd set to the repo itself — no `--repo` flag.
    let report_output = run_command_with_home(
        home.path(),
        &["report"],
        &[("CLAUDE_CONFIG_DIR", claude_config.path().to_str().unwrap())],
        Some(repo.path()),
    );
    assert!(report_output.status.success());
    let stdout = String::from_utf8_lossy(&report_output.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let rows = parsed.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["repo"], "remote:github.com/someone/example");
}

#[cfg(feature = "analytics")]
#[test]
fn daily_chip_shows_a_repo_segment_for_the_current_repo() {
    let (mut cmd, home) = isolated();
    write_analytics_config(home.path());

    let repo = tempfile::tempdir().unwrap();
    write_git_remote(repo.path(), "https://github.com/kerryhatcher/ferrisbar.git");

    let claude_config = tempfile::tempdir().unwrap();
    let transcripts = claude_config.path().join("projects").join("proj");
    fs::create_dir_all(&transcripts).unwrap();
    let today = today_utc_date();
    fs::write(
        transcripts.join("a.jsonl"),
        format!(
            r#"{{"cwd":"{}","timestamp":"{today}T10:00:00Z","requestId":"req_1","message":{{"model":"claude-sonnet-5","id":"msg_1","usage":{{"input_tokens":1000000}}}}}}"#,
            escape_for_string_literal(repo.path())
        ),
    )
    .unwrap();

    // Real ingestion: same as the existing report_reflects_usage_ingested
    // test, populating both cost-cache.json and the analytics store.
    cmd.env("CLAUDE_CONFIG_DIR", claude_config.path().to_str().unwrap())
        .env_remove("FERRISBAR_COST_TTL_SECONDS")
        .args(["--internal-refresh-daily-cost"]);
    let refresh_output = cmd
        .output()
        .expect("failed to run --internal-refresh-daily-cost");
    assert!(refresh_output.status.success());

    // A normal render (no subcommand), sharing the same home so it reads
    // the cache/store the refresh above just wrote. `FERRISBAR_COST_TTL_SECONDS`
    // must not stay at isolated()'s default of "0" here — that value means
    // "disable the daily line entirely," which would hide the very segment
    // this test is checking for, not just skip a background refresh.
    let mut render_cmd = command_with_home(home.path());
    render_cmd
        .env("CLAUDE_CONFIG_DIR", claude_config.path().to_str().unwrap())
        .env_remove("FERRISBAR_COST_TTL_SECONDS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let payload = format!(
        r#"{{"model":{{"display_name":"Sonnet"}},"workspace":{{"current_dir":"{}"}},"context_window":{{"remaining_percentage":100.0,"total_tokens":1000000}}}}"#,
        escape_for_string_literal(repo.path())
    );
    let mut child = render_cmd.spawn().expect("failed to spawn ferrisbar");
    child
        .stdin
        .take()
        .expect("child stdin handle")
        .write_all(payload.as_bytes())
        .expect("failed to write to child stdin");
    let output = child.wait_with_output().expect("failed to wait on child");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);

    let daily_chip_line = stdout.lines().nth(1).unwrap_or("");
    assert!(
        daily_chip_line.contains("repo"),
        "expected a repo segment on the daily chip line: {stdout}"
    );
    assert!(
        daily_chip_line.contains('$'),
        "expected a dollar amount on the daily chip line: {stdout}"
    );
}

#[cfg(feature = "analytics")]
#[test]
fn report_with_no_data_yet_prints_an_empty_array_and_exits_zero() {
    let output = run_command(&["report", "--all"], &[], None);
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "[]");
}

// Mirror image of the three `#[cfg(feature = "analytics")]` tests above:
// this one checks the *other* build's behavior (that `report` exits
// nonzero when the feature is off), so it's gated the opposite way.
#[cfg(not(feature = "analytics"))]
#[test]
fn report_without_the_analytics_feature_exits_nonzero() {
    let output = run_command(&["report"], &[], None);
    assert!(!output.status.success());
}

#[test]
fn setup_honors_claude_config_dir_over_home() {
    let config_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let output = run_command(
        &["setup"],
        &[
            ("CLAUDE_CONFIG_DIR", config_dir.path().to_str().unwrap()),
            ("HOME", home.path().to_str().unwrap()),
        ],
        None,
    );

    assert!(output.status.success());

    let settings_path = config_dir.path().join("settings.json");
    let contents = fs::read_to_string(&settings_path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&contents).unwrap();
    assert_eq!(
        value["statusLine"]["command"].as_str().unwrap(),
        env!("CARGO_BIN_EXE_ferrisbar")
    );

    let bogus_home_settings_path = home.path().join(".claude").join("settings.json");
    assert!(!bogus_home_settings_path.exists());
}

#[test]
fn setup_fails_loudly_when_config_dir_unresolvable() {
    let (mut cmd, _home) = isolated();
    cmd.args(["setup"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("HOME")
        .env_remove("CLAUDE_CONFIG_DIR");
    let mut child = cmd.spawn().expect("failed to spawn ferrisbar");
    drop(child.stdin.take());
    let output = child.wait_with_output().expect("failed to wait on child");

    assert!(!output.status.success());
    assert_ne!(output.stderr.len(), 0);
}

fn run(cmd: &mut std::process::Command, stdin: &str) -> (String, bool) {
    use std::io::Write as _;
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.success(),
    )
}

const PAYLOAD: &str = r#"{"model":{"display_name":"Claude"},"workspace":{"current_dir":"/tmp/demo"},"session_id":"s1"}"#;

#[test]
fn a_normal_render_creates_the_config_file() {
    let (mut cmd, home) = isolated();
    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(stdout.contains("Claude"));
    assert!(
        config_dir(home.path()).join("config.toml").exists(),
        "the config file is created on first run"
    );
}

#[test]
fn a_malformed_config_still_renders_and_is_left_untouched() {
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    let original = "not = = toml";
    std::fs::write(dir.join("config.toml"), original).unwrap();

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(
        stdout.contains("Claude"),
        "a broken config must not blank the statusline"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("config.toml")).unwrap(),
        original
    );

    let log = log_file(home.path());
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("config_parse_failed"),
        "the failure is diagnosable"
    );
}

#[test]
fn stdout_is_identical_with_and_without_a_config_file() {
    let (mut first, home_a) = isolated();
    let (baseline, _) = run(&mut first, PAYLOAD);

    // Second run: the config file now exists from the first run.
    let mut second = command_with_home(home_a.path());
    let (with_config, _) = run(&mut second, PAYLOAD);

    assert_eq!(
        baseline, with_config,
        "config presence must not alter output"
    );
}

#[test]
fn logging_disabled_creates_no_log_directory() {
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "[log]\nenabled = false\n").unwrap();

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(stdout.contains("Claude"));
    assert!(!data_dir(home.path()).join("logs").exists());
}

/// A `Command` with `HOME`/`APPDATA`/`LOCALAPPDATA` and every var in
/// `OVERRIDABLE_ENV_VARS` removed — the opposite of `command_with_home`,
/// for the tests that deliberately exercise an unresolvable base directory.
fn command_without_home() -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ferrisbar"));
    cmd.env_remove("HOME")
        .env_remove("APPDATA")
        .env_remove("LOCALAPPDATA");
    for var in OVERRIDABLE_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}

#[test]
fn an_unresolvable_home_still_renders() {
    let mut cmd = command_without_home();

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(stdout.contains("Claude"));
}

#[test]
fn no_stray_directory_is_created_when_home_is_unset() {
    let scratch = tempfile::tempdir().unwrap();
    let mut cmd = command_without_home();
    cmd.current_dir(scratch.path());

    let (_, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(
        !scratch.path().join("ferrisbar").exists(),
        "an empty HOME must never produce a relative path that lands in the user's repo"
    );
}

#[test]
fn env_var_beats_the_config_file_for_the_claude_dir() {
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config.toml"),
        format!(
            "[claude]\nconfig_dir = \"{}\"\n",
            escape_for_string_literal(&home.path().join("from-file"))
        ),
    )
    .unwrap();

    // The env var points at a todos dir containing an active task; the
    // file points somewhere empty. The task appearing proves env won.
    let from_env = home.path().join("from-env");
    std::fs::create_dir_all(from_env.join("todos")).unwrap();
    std::fs::write(
        from_env.join("todos").join("s1-agent-s1.json"),
        r#"[{"content":"Ship it","status":"in_progress","activeForm":"Shipping it"}]"#,
    )
    .unwrap();
    cmd.env("CLAUDE_CONFIG_DIR", &from_env);

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(
        stdout.contains("Shipping it"),
        "CLAUDE_CONFIG_DIR must still win"
    );
}

#[test]
fn ferrisbar_log_level_env_var_beats_the_config_file() {
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "[log]\nlevel = \"off\"\n").unwrap();
    cmd.env("FERRISBAR_LOG_LEVEL", "debug");

    let (_, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    let log = log_file(home.path());
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("\"event\":\"render\""),
        "FERRISBAR_LOG_LEVEL must override level = \"off\" in the file"
    );
}

/// Duplicates `cost::civil_from_days`/`today_utc_date` for fixture purposes
/// only. `tests/cli.rs` drives the compiled binary as a black box — it has
/// no visibility into `src/cost.rs`'s internals — so a cache fixture that
/// needs to look like "today" to the binary has to compute "today" the same
/// way. The algorithm itself is unit-tested in `src/cost.rs`; this copy only
/// needs to agree with it well enough to seed a fixture.
fn today_utc_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    #[allow(clippy::cast_possible_wrap)]
    let days = (secs as i64).div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    #[allow(clippy::cast_sign_loss)]
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    #[allow(clippy::cast_possible_wrap)]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    #[allow(clippy::cast_possible_truncation)]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    #[allow(clippy::cast_possible_truncation)]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[test]
fn daily_cost_chip_reads_a_preseeded_cache() {
    let (mut cmd, home) = isolated();
    cmd.env("FERRISBAR_COST_TTL_SECONDS", "90");
    std::fs::create_dir_all(data_dir(home.path())).unwrap();
    std::fs::write(
        data_dir(home.path()).join("cost-cache.json"),
        format!(
            r#"{{"date":"{}","total_usd":4.2,"by_model":[["claude-sonnet-5",4.2]]}}"#,
            today_utc_date()
        ),
    )
    .unwrap();

    let (out, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(out.contains("$4.20"), "got: {out:?}");
    assert!(out.contains("today"));
    assert!(out.contains("Sonnet"));
    assert!(out.contains('\n'), "the daily total is on its own line");
}

#[test]
fn daily_cost_chip_ignores_a_stale_dated_cache() {
    let (mut cmd, home) = isolated();
    cmd.env("FERRISBAR_COST_TTL_SECONDS", "90");
    std::fs::create_dir_all(data_dir(home.path())).unwrap();
    std::fs::write(
        data_dir(home.path()).join("cost-cache.json"),
        r#"{"date":"2000-01-01","total_usd":4.2,"by_model":[]}"#,
    )
    .unwrap();

    let (out, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(
        !out.contains('\n'),
        "a previous day's cache is not shown: {out:?}"
    );
}

#[test]
fn daily_cost_chip_absent_with_no_cache_and_zero_ttl() {
    // command_with_home() defaults FERRISBAR_COST_TTL_SECONDS to "0".
    let (mut cmd, _home) = isolated();

    let (out, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(!out.contains('\n'));
}

/// Shells out to `id -u` rather than an `unsafe extern "C" geteuid` binding —
/// this is test-only code and the project otherwise has zero unsafe in its
/// dependency-light build.
#[cfg(unix)]
fn running_as_root() -> bool {
    std::process::Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .is_some_and(|s| s.trim() == "0")
}

/// spec:500 — a non-writable data directory still renders. Unix-only:
/// Windows has no equivalent of a mode-based read-only directory reachable
/// from a normal test process. Skipped (not asserted vacuously) under root,
/// which bypasses directory permission checks entirely.
#[cfg(unix)]
#[test]
fn a_non_writable_data_directory_still_renders() {
    use std::os::unix::fs::PermissionsExt;

    if running_as_root() {
        eprintln!("skipping: running as root, permission checks do not apply");
        return;
    }

    let (mut cmd, home) = isolated();
    let data_dir = data_dir(home.path());
    std::fs::create_dir_all(&data_dir).unwrap();
    let original_mode = std::fs::metadata(&data_dir).unwrap().permissions().mode();
    std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    // Force an actual write attempt. At the default `warn` level the only
    // event a clean payload generates is the `render` debug event, which
    // Logger::log filters out before ever calling append — so nothing would
    // touch the read-only directory and the chmod above would be inert.
    cmd.env("FERRISBAR_LOG_LEVEL", "debug");

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    // Restore before the tempdir is cleaned up.
    std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(original_mode)).unwrap();

    assert!(ok);
    assert!(
        stdout.contains("Claude"),
        "logging must degrade silently rather than blank the statusline"
    );
}

#[test]
fn ferrisbar_log_level_env_var_re_enables_logging_disabled_in_the_file() {
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "[log]\nenabled = false\n").unwrap();
    cmd.env("FERRISBAR_LOG_LEVEL", "debug");

    let (_, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    let log = log_file(home.path());
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("\"event\":\"render\""),
        "FERRISBAR_LOG_LEVEL must be able to re-enable logging even when \
         enabled = false in the file — env beats file, including for the \
         user turning logging back on for one session"
    );
}

#[test]
fn concurrent_renders_never_produce_a_corrupt_archive() {
    // Division of labor with the unit test suite: `O_EXCL` exclusivity of
    // the rotation lock is pinned by `log.rs`'s
    // `a_held_lock_defers_rotation_without_losing_the_line`, which fails
    // under a `create_new` -> `create` mutation. This e2e test cannot detect
    // that same mutation — a losing writer under a broken lock still
    // produces a valid-but-misnumbered archive, and the real race window is
    // microseconds wide against millisecond-scale process spawn — so it is
    // not this test's job to prove exclusivity. Its job is the thing only a
    // multi-process test can show: twelve real processes contending on the
    // same log directory produce at least two genuine rotations, every
    // resulting archive decompresses cleanly, and no lock file is left
    // behind.
    use std::io::{Read as _, Write as _};

    let home = tempfile::tempdir().unwrap();
    let config_dir = config_dir(home.path());
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        "[log]\nlevel = \"debug\"\nmax_size_bytes = 4096\nmax_archives = 5\n",
    )
    .unwrap();

    // Pre-seed the log past max_size_bytes so the very first render rotates.
    // Without this the test passes trivially with zero archives.
    let logs = data_dir(home.path()).join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let log_file = logs.join("ferrisbar.jsonl");
    std::fs::write(&log_file, format!("{}\n", "s".repeat(8192))).unwrap();

    // A model name long enough that the "render" debug line it produces
    // (which embeds `model={name}`) alone exceeds max_size_bytes. With a
    // short payload only the first process ever rotates (it consumes the
    // pre-seed; the other eleven see a small, freshly-rotated file and
    // never attempt rotation), so `archives` is trivially 1 and the lock
    // sees no real contention. The fat payload makes every rotation
    // re-oversize the log file it recreates, producing several genuine
    // rotation episodes across the 12 processes.
    let fat_payload = format!(
        r#"{{"model":{{"display_name":"{}"}},"workspace":{{"current_dir":"/tmp/demo"}},"session_id":"s1"}}"#,
        "M".repeat(6000)
    );

    let mut children = Vec::new();
    for _ in 0..12 {
        let mut cmd = command_with_home(home.path());
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(fat_payload.as_bytes())
            .unwrap();
        children.push(child);
    }
    for child in children {
        // wait_with_output, not wait: the children have piped stdout, and
        // waiting without draining the pipe can deadlock.
        assert!(child.wait_with_output().unwrap().status.success());
    }

    let mut archives = 0;
    for entry in std::fs::read_dir(&logs).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "gz") {
            archives += 1;
            let mut out = String::new();
            flate2::read::GzDecoder::new(std::fs::File::open(&path).unwrap())
                .read_to_string(&mut out)
                .unwrap_or_else(|e| panic!("{} is corrupt: {e}", path.display()));
        }
    }
    assert!(
        archives >= 2,
        "expected multiple concurrent rotations, got {archives} archive(s) — \
         if this is 1, the processes are not contending and the test is vacuous"
    );
    assert!(
        !logs.join(".rotate.lock").exists(),
        "no lock may be left behind"
    );
}

#[test]
fn budget_line_uses_the_plans_real_percentages_from_the_payload() {
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("config.toml"),
        "[budget]\nenabled = true\nshow_session = false\n",
    )
    .unwrap();
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            br#"{"model":{"display_name":"Sonnet"},"rate_limits":{"five_hour":{"used_percentage":24},"seven_day":{"used_percentage":81}}}"#,
        )
        .unwrap();
    let out = String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned();
    assert!(out.contains("wk") && out.contains("81%"), "{out}");
    assert!(out.contains("5h") && out.contains("24%"), "{out}");
}

#[test]
fn subscription_mode_hides_session_daily_and_monthly_bars() {
    let (mut cmd, home) = isolated();
    let dir = config_dir(home.path());
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("config.toml"),
        "[budget]\nenabled = true\nmode = \"subscription\"\n",
    )
    .unwrap();
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            br#"{"model":{"display_name":"Opus"},"cost":{"total_cost_usd":5.0},"rate_limits":{"five_hour":{"used_percentage":15},"seven_day":{"used_percentage":2}}}"#,
        )
        .unwrap();
    let out = String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned();
    // Check only the budget line. The first line carries the cwd's directory
    // name, which can contain any of these substrings.
    let budget = out.lines().find(|l| l.contains("5h")).unwrap_or_default();
    assert!(budget.contains("wk") && budget.contains("2%"), "{out}");
    assert!(budget.contains("5h") && budget.contains("15%"), "{out}");
    assert!(!budget.contains("sess"), "{out}");
    assert!(!budget.contains("day"), "{out}");
    assert!(!budget.contains("mo"), "{out}");
}

#[test]
fn openrouter_without_a_key_fails_fast_and_names_the_variable() {
    // An empty value counts as unset, so this never reaches the network.
    let output = run_command(&["openrouter"], &[("OPENROUTER_API_KEY", "")], None);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("OPENROUTER_API_KEY"), "{stderr}");
    assert_eq!(output.stdout.len(), 0);
}

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// Writes `config.toml` (the `[heykerry]` block plus any `extra` TOML) and a
/// status file under `home`, returning the status file's path.
fn write_heykerry_setup(home: &Path, status_json: &str, enabled: bool, extra: &str) -> PathBuf {
    let dir = config_dir(home);
    fs::create_dir_all(&dir).unwrap();
    let status = home.join("s.json");
    fs::write(&status, status_json).unwrap();
    fs::write(
        dir.join("config.toml"),
        format!(
            "{extra}\n[heykerry]\nenabled = {enabled}\npath = \"{}\"\n",
            escape_for_string_literal(&status)
        ),
    )
    .unwrap();
    status
}

fn heykerry_status_json(heartbeat: f64, alert_at: f64) -> String {
    format!(
        r#"{{"version":1,"heartbeat":{heartbeat},"last_poll_ok":{heartbeat},"interval":30.0,"notifier":null,"problems":[],"last_alert":{{"at":{alert_at},"author":"Alex Smith","where":"DM","kind":"dm"}}}}"#
    )
}

#[test]
fn heykerry_line_is_the_last_line_when_an_alert_is_recent() {
    let (mut cmd, home) = isolated();
    let now = unix_now();
    let baseline = run(&mut command_with_home(home.path()), PAYLOAD).0;
    write_heykerry_setup(
        home.path(),
        &heykerry_status_json(now, now - 60.0),
        true,
        "",
    );

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    let last = stdout.lines().last().unwrap();
    assert!(
        last.contains("Alex Smith") && last.contains("DM"),
        "{stdout:?}"
    );
    let earlier: Vec<&str> = stdout.lines().collect();
    let earlier = &earlier[..earlier.len() - 1];
    assert_eq!(
        earlier.join("\n"),
        baseline,
        "earlier lines must be unchanged"
    );
}

#[test]
fn heykerry_line_reports_down_for_a_stale_heartbeat() {
    let (mut cmd, home) = isolated();
    let now = unix_now();
    write_heykerry_setup(
        home.path(),
        &heykerry_status_json(now - 1000.0, now - 2000.0),
        true,
        "",
    );

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    let last = stdout.lines().last().unwrap();
    assert!(last.contains("heykerry: down"), "{stdout:?}");
    assert!(!last.contains("Alex Smith"), "{stdout:?}");
}

#[test]
fn heykerry_line_is_absent_when_disabled_or_the_file_is_missing() {
    let now = unix_now();
    let (mut cmd, home) = isolated();
    write_heykerry_setup(
        home.path(),
        &heykerry_status_json(now, now - 60.0),
        false,
        "",
    );
    let baseline = run(&mut command_with_home(home.path()), PAYLOAD).0;
    let (stdout, ok) = run(&mut cmd, PAYLOAD);
    assert!(ok);
    assert!(!stdout.contains("Alex Smith"), "disabled: {stdout:?}");
    assert!(!stdout.contains("heykerry"), "disabled: {stdout:?}");
    assert_eq!(stdout.lines().count(), baseline.lines().count());

    let (mut cmd, home) = isolated();
    let status = write_heykerry_setup(home.path(), "{}", true, "");
    fs::remove_file(status).unwrap();
    let (stdout, ok) = run(&mut cmd, PAYLOAD);
    assert!(ok);
    assert!(!stdout.contains("heykerry"), "missing: {stdout:?}");
    assert!(!stdout.contains("Alex Smith"), "missing: {stdout:?}");
}

#[test]
fn heykerry_garbled_status_file_does_not_break_the_rest_of_the_statusline_and_is_logged() {
    let (mut cmd, home) = isolated();
    write_heykerry_setup(home.path(), "{ not json", true, "[log]\nlevel = \"warn\"\n");

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(stdout.contains("Claude"), "{stdout:?}");
    assert!(!stdout.contains("heykerry"), "{stdout:?}");
    let log = fs::read_to_string(log_file(home.path())).unwrap();
    assert!(log.contains("heykerry_status_unreadable"), "{log}");
}

#[test]
fn heykerry_empty_home_reads_nothing_relative_to_the_working_directory() {
    let (mut cmd, home) = isolated();
    let cwd = tempfile::tempdir().unwrap();
    let state = cwd.path().join(".local/state/heykerry");
    fs::create_dir_all(&state).unwrap();
    let now = unix_now();
    fs::write(
        state.join("statusline.json"),
        heykerry_status_json(now, now - 60.0),
    )
    .unwrap();
    write_heykerry_setup(home.path(), "{}", true, "");
    cmd.env("HOME", "").current_dir(cwd.path());

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(!stdout.contains("Alex Smith"), "{stdout:?}");
}

#[test]
fn heykerry_down_is_shown_even_when_an_optional_field_is_malformed() {
    let (mut cmd, home) = isolated();
    let now = unix_now();
    let stale = now - 1000.0;
    write_heykerry_setup(
        home.path(),
        &format!(
            r#"{{"version":1,"heartbeat":{stale},"problems":[7],"last_alert":{{"at":{stale},"author":null,"where":"DM","kind":"dm"}}}}"#
        ),
        true,
        "",
    );

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(
        stdout.lines().last().unwrap().contains("heykerry: down"),
        "{stdout:?}"
    );
}

#[test]
fn heykerry_unsupported_version_shows_nothing_and_is_logged() {
    let (mut cmd, home) = isolated();
    let now = unix_now();
    write_heykerry_setup(
        home.path(),
        &format!(r#"{{"version":2,"heartbeat":{}}}"#, now - 1000.0),
        true,
        "[log]\nlevel = \"warn\"\n",
    );

    let (stdout, ok) = run(&mut cmd, PAYLOAD);

    assert!(ok);
    assert!(!stdout.contains("heykerry"), "{stdout:?}");
    let log = fs::read_to_string(log_file(home.path())).unwrap();
    assert!(log.contains("heykerry_status_unreadable"), "{log}");
    assert!(log.contains("unsupported"), "{log}");
}
