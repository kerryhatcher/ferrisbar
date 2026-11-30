mod analytics;
mod config;
mod config_dir;
mod context_bar;
mod cost;
mod cost_cache;
mod git;
mod heykerry;
mod layout;
mod log;
mod openrouter;
mod paths;
mod payload;
mod repo_identity;
mod setup;
mod todo;

use payload::Payload;
use std::env;
use std::io::Read;
use std::path::{Path, PathBuf};

fn resolve_todos_dir(cfg: &config::Config) -> PathBuf {
    config_dir::claude_config_dir(Some(&cfg.claude.config_dir)).join("todos")
}

fn resolve_transcripts_dir(cfg: &config::Config) -> PathBuf {
    config_dir::claude_config_dir(Some(&cfg.claude.config_dir)).join("projects")
}

/// Environment beats file, applied before the logger reads the config.
///
/// An explicit, non-`"off"` `FERRISBAR_LOG_LEVEL` also forces
/// `enabled = true`: it is the documented escape hatch for turning logging
/// back on for one session without editing the file, and that must work
/// even when the file says `enabled = false`. `FERRISBAR_LOG_LEVEL=off`
/// still disables, via `Logger::new`'s existing `level != Off` check.
fn apply_env_overrides(cfg: &mut config::Config) {
    if let Some(path) = env::var("FERRISBAR_LOG_PATH")
        .ok()
        .filter(|v| !v.is_empty())
    {
        cfg.log.path = path;
    }
    if let Some(level) = env::var("FERRISBAR_LOG_LEVEL")
        .ok()
        .filter(|v| !v.is_empty())
    {
        if !level.trim().eq_ignore_ascii_case("off") {
            cfg.log.enabled = true;
        }
        cfg.log.level = level;
    }
    // A quick, file-free way to silence the daily-cost background refresh —
    // handy in CI/tests, where spawning a detached process per render is
    // pure noise, and for a one-off session where the feature is unwanted.
    if let Some(ttl) = env::var("FERRISBAR_COST_TTL_SECONDS")
        .ok()
        .filter(|v| !v.is_empty())
        .and_then(|v| v.parse().ok())
    {
        cfg.cost.ttl_seconds = ttl;
    }
}

/// Debug aid: when `FERRISBAR_CAPTURE_PAYLOAD` names a file, the raw stdin
/// payload of this render is written there (replacing any previous capture,
/// so the file never grows). Exists so a user can grab the exact JSON Claude
/// Code sends — e.g. to see which rate-limit fields their plan exposes —
/// without wrapping the binary in a `tee`. Fails soft: a write error is
/// logged, never surfaced on stdout.
fn capture_payload(logger: &log::Logger, input: &str) {
    let Some(path) = env::var_os("FERRISBAR_CAPTURE_PAYLOAD").filter(|v| !v.is_empty()) else {
        return;
    };
    if let Err(e) = std::fs::write(&path, input) {
        logger.log(&log::warn("payload_capture_failed", e.to_string()));
    }
}

/// Appends the heykerry line on its own row when enabled and there is
/// something to show. An unreadable status file is logged and never disturbs
/// the rest of the render.
fn append_heykerry_line(
    output: &mut String,
    cfg: &config::Config,
    logger: &log::Logger,
    session_id: &str,
) {
    // A clock before the epoch reads as 0 rather than panicking.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| !h.as_os_str().is_empty());
    let (line, diagnostic) = heykerry::line(&cfg.heykerry, home.as_deref(), now);
    if let Some(msg) = diagnostic {
        let mut event = log::warn("heykerry_status_unreadable", msg);
        event.session_id = Some(session_id.to_string());
        logger.log(&event);
    }
    if let Some(line) = line {
        output.push('\n');
        output.push_str(&line);
    }
}

fn flush_config_warnings(logger: &log::Logger, warnings: &[config::ParseWarning]) {
    for warning in warnings {
        match warning {
            config::ParseWarning::Syntax(msg) => {
                logger.log(&log::warn("config_parse_failed", msg.clone()));
            }
            config::ParseWarning::Create(msg) => {
                logger.log(&log::warn("config_unavailable", msg.clone()));
            }
        }
    }
}

/// Returns `true` when a subcommand consumed this invocation, meaning `main`
/// should return without reading stdin. `setup` runs to completion (or
/// exits the process on failure) before returning `true`; an unknown
/// subcommand exits the process directly.
///
/// `--internal-refresh-daily-cost` is undocumented on purpose: it exists
/// only so `cost_cache::spawn_refresh` can re-invoke this same binary as a
/// detached background process (see that module's docs), never something a
/// user types themselves.
fn dispatch_subcommand(
    cfg: &config::Config,
    data_dir: Option<&Path>,
    logger: &log::Logger,
) -> bool {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [] => false,
        [cmd] if cmd == "--internal-refresh-daily-cost" => {
            if let Some(data_dir) = data_dir {
                // Unpriced models mean every total is an undercount; say so
                // in the log rather than failing silently.
                for model in cost::refresh_daily_cache(
                    &resolve_transcripts_dir(cfg),
                    data_dir,
                    cfg.analytics.enabled,
                    cfg.budget.weekly_anchor,
                ) {
                    logger.log(&log::warn(
                        "unpriced_model",
                        format!("no pricing entry for model {model}; its usage counts as $0"),
                    ));
                }
            }
            true
        }
        [cmd] if cmd == "setup" => {
            if let Err(e) = setup::run(false, cfg) {
                eprintln!("{e}");
                std::process::exit(1);
            }
            true
        }
        [cmd, flag] if cmd == "setup" && flag == "--project" => {
            if let Err(e) = setup::run(true, cfg) {
                eprintln!("{e}");
                std::process::exit(1);
            }
            true
        }
        [cmd, rest @ ..] if cmd == "report" => {
            run_report(data_dir, rest);
            true
        }
        [cmd] if cmd == "openrouter" => {
            std::process::exit(openrouter::run());
        }
        _ => {
            let program = env::args().next().unwrap_or_default();
            let program_name = Path::new(&program).file_name().map_or_else(
                || "ferrisbar".to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            eprintln!("{}", usage_line(&program_name));
            std::process::exit(1);
        }
    }
}

fn usage_line(program_name: &str) -> String {
    #[cfg(feature = "analytics")]
    {
        format!(
            "Usage: {program_name} [setup [--project]] [openrouter] [report [--repo KEY] [--from DATE] [--to DATE] [--all] [--format json|csv]]"
        )
    }
    #[cfg(not(feature = "analytics"))]
    {
        format!("Usage: {program_name} [setup [--project]] [openrouter]")
    }
}

#[cfg(feature = "analytics")]
fn run_report(data_dir: Option<&Path>, args: &[String]) {
    let Some(data_dir) = data_dir else {
        eprintln!("ferrisbar report: no data directory available on this platform");
        std::process::exit(1);
    };
    let opts = match analytics::parse_report_args(args) {
        Ok(opts) => opts,
        Err(msg) => {
            eprintln!("ferrisbar report: {msg}");
            std::process::exit(1);
        }
    };
    let cwd = env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let default_key = repo_identity::resolve(&cwd).key;
    print!("{}", analytics::render(data_dir, &default_key, &opts));
}

#[cfg(not(feature = "analytics"))]
fn run_report(_data_dir: Option<&Path>, _args: &[String]) {
    eprintln!("ferrisbar report: built without the `analytics` feature");
    std::process::exit(1);
}

/// Logs the one `debug`-level `render` event per invocation. `used_pct` is
/// `None` when the payload carried no `context_window.remaining_percentage`,
/// in which case the gauge itself is also omitted from the statusline.
fn log_render_event(
    logger: &log::Logger,
    session_id: String,
    model: &str,
    dirname: &str,
    acw: f64,
    used_pct: Option<u8>,
    elapsed: std::time::Duration,
) {
    let used_pct_str = used_pct.map_or_else(|| "none".to_string(), |v| v.to_string());
    let elapsed_micros = elapsed.as_micros();
    let mut render = log::debug(
        "render",
        format!(
            "model={model} dir={dirname} acw={acw} used_pct={used_pct_str} \
             elapsed_micros={elapsed_micros}"
        ),
    );
    render.session_id = Some(session_id);
    logger.log(&render);
}

// `main` is the render pipeline read top to bottom; each stage is already a
// helper, and splitting it further would only scatter the order of the lines.
#[allow(clippy::too_many_lines)]
fn main() {
    let start = std::time::Instant::now();

    // Config and logging come up before anything else can fail, so the
    // failures below are reportable.
    let (mut cfg, warnings) = config::load(paths::config_file().as_deref());
    apply_env_overrides(&mut cfg);

    let data_dir = paths::data_dir();
    let logger = log::Logger::new(&cfg, data_dir.as_deref());
    flush_config_warnings(&logger, &warnings);

    if dispatch_subcommand(&cfg, data_dir.as_deref(), &logger) {
        return;
    }

    let mut input = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut input) {
        logger.log(&log::warn("stdin_read_failed", e.to_string()));
        return;
    }

    capture_payload(&logger, &input);

    let payload = match serde_json::from_str::<Payload>(&input) {
        Ok(payload) => payload,
        Err(e) => {
            // Empty stdin is the documented no-op, not a fault.
            if !input.trim().is_empty() {
                logger.log(&log::warn("stdin_parse_failed", e.to_string()));
            }
            return;
        }
    };

    let process_cwd = env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cwd = payload.cwd(&process_cwd);
    let model_name = payload.model_name();
    let model = payload.effort_level().map_or_else(
        || model_name.clone(),
        |effort| format!("{model_name} - {effort}"),
    );
    let session_id = payload.session_id();

    let acw: f64 = env::var("CLAUDE_CODE_AUTO_COMPACT_WINDOW")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|v: &f64| *v > 0.0)
        .unwrap_or(cfg.claude.auto_compact_window);
    let ctx = context_bar::render(
        payload.remaining_percentage(),
        payload.total_tokens(),
        acw,
        &cfg.display,
    );

    let todos_dir = resolve_todos_dir(&cfg);
    let (task, todo_diagnostic) = todo::active_task(&session_id, &todos_dir);
    if let Some(msg) = todo_diagnostic {
        let mut event = log::warn("todo_file_unreadable", msg);
        event.session_id = Some(session_id.clone());
        logger.log(&event);
    }

    let dirname = Path::new(&cwd)
        .file_name()
        .map_or_else(|| cwd.clone(), |n| n.to_string_lossy().into_owned());
    let branch = git::branch_name(&cwd);

    let session_cost = cfg
        .cost
        .show_session
        .then(|| payload.session_cost_usd())
        .flatten();
    let mut output = layout::compose_statusline(
        &model,
        &ctx,
        task.as_deref(),
        &dirname,
        cfg.display.show_task,
        session_cost,
        branch.as_deref(),
    );
    if let Some(daily) =
        cost::daily_chip(&cfg.cost, data_dir.as_deref(), &cwd, cfg.analytics.enabled)
    {
        output.push('\n');
        output.push_str(&daily);
    }
    if let Some(budget) = cost::budget_line(
        &cfg.budget,
        &cfg.cost,
        &cfg.display,
        data_dir.as_deref(),
        session_cost,
        payload.plan_usage(),
    ) {
        output.push('\n');
        output.push_str(&budget);
    }
    append_heykerry_line(&mut output, &cfg, &logger, &session_id);

    let used_pct = payload
        .remaining_percentage()
        .map(|remaining| context_bar::compute_used(remaining, payload.total_tokens(), acw));
    log_render_event(
        &logger,
        session_id,
        &model,
        &dirname,
        acw,
        used_pct,
        start.elapsed(),
    );

    print!("{output}");
}
