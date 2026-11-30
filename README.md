<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/header-dark.svg">
    <img src="assets/header.svg" width="720" alt="ferrisbar — a Claude Code statusline renderer, written in Rust">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/kerryhatcher/ferrisbar/actions/workflows/ci.yml"><img src="https://github.com/kerryhatcher/ferrisbar/actions/workflows/ci.yml/badge.svg" alt="CI build status"></a>
  <a href="https://crates.io/crates/ferrisbar"><img src="https://img.shields.io/crates/v/ferrisbar?color=E05D28" alt="Latest version on crates.io"></a>
  <a href="#-license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-E05D28" alt="License: MIT OR Apache-2.0"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/rust-1.85.1%2B-E05D28?logo=rust&logoColor=white" alt="Minimum supported Rust version 1.85.1"></a>
  <a href="https://github.com/kerryhatcher/ferrisbar/issues"><img src="https://img.shields.io/github/issues/kerryhatcher/ferrisbar?color=E05D28" alt="Open issues"></a>
</p>

**ferrisbar** renders the [Claude Code](https://claude.com/claude-code)
statusline — your model, the task you are on *right now*, the directory, and a
context-window gauge that runs green → yellow → orange → blinking red before
auto-compaction hits.

<p align="center">
    <img src="assets/demo.svg" width="880" alt="Terminal showing the ferrisbar statusline at four context levels: green and empty at 0%, yellow and half full at 50%, orange at 70%, and blinking red with a skull at 85%">
</p>

<p align="center">
    <img src="assets/screenshot.png" width="880" alt="ferrisbar running at the bottom of a live Claude Code session, showing the model, the in-progress task, the directory, and a green context bar at 25%">
</p>

<p align="center">
  <sub>The bottom line is ferrisbar, in a real session.</sub>
</p>

## ✨ Features

- **📊 A context gauge that means something** — the bar reports how much of
  your *usable* window is gone, not the raw token count.
  [Here is why those differ](#-why-ferrisbar).
- **🎯 Shows your current task** — reads the
  [task list](https://docs.claude.com/en/docs/claude-code/overview) Claude Code
  maintains while it works and surfaces the one item marked `in_progress`, so
  the line says what the agent is *doing*, not just where it is. Claude Code
  2.1.220 moved where it keeps those files, so this segment does not currently
  appear on recent versions —
  [#4](https://github.com/kerryhatcher/ferrisbar/issues/4) tracks the fix.
- **🚦 Escalating urgency** — [green](#-configuration) under 50%, yellow to
  65%, orange to 80%, then a blinking red bar with a 💀 so you notice before
  you get compacted.
- **🌿 Your git branch, right next to the folder** — read straight off
  `.git/HEAD`, no `git` subprocess. Omitted outside a repository.
- **💰 Cost, at a glance** — this session's running cost next to the context
  gauge, and today's total across every session with a per-model split on
  its own line, estimated from your local transcripts. [Configurable, and
  never a billing source of record](#-configuration).
- **📅 Budget windows** — opt-in mini progress bars against $ limits you set
  for the current session, today, this week, this month, and the rolling
  5-hour rate-limit block, color-coded the same as the context gauge.
  [Off by default](#-configuration).
- **⚡ Fast and dependency-light** — one [Rust](https://www.rust-lang.org)
  binary and four runtime crates ([serde](https://serde.rs) and
  [serde_json](https://docs.rs/serde_json) for the payload,
  [toml](https://docs.rs/toml) for the [config file](#-configuration),
  [flate2](https://docs.rs/flate2) for log rotation). No interpreter to start
  on every single prompt render.
- **🔧 One-command wiring** — [`ferrisbar setup`](#wiring-it-into-claude-code)
  edits your settings in place and preserves every other key.
- **🛡️ Never breaks your prompt** — partial or wrong-typed JSON
  [drops just the affected segment](#-reference-the-input-contract), and input
  that is not JSON at all prints nothing and exits `0`. Neither path puts a
  stack trace in your prompt.

## 🚀 Quick Start

```bash
cargo install ferrisbar
ferrisbar setup
```

Start a new [Claude Code](https://claude.com/claude-code) session and the
statusline is live. Claude Code reads `statusLine` once at session start, so an
already-running session will not pick it up.

## 📖 Contents

- [Why ferrisbar](#-why-ferrisbar)
- [Installation](#-installation)
- [Usage](#-usage)
- [Configuration](#-configuration)
- [Reference: the input contract](#-reference-the-input-contract)
- [Contributing](#-contributing)
- [Getting help](#-getting-help)
- [License](#-license)
- [Acknowledgements](#-acknowledgements)

## 🤔 Why ferrisbar

**The number Claude Code hands you is not the number you care about.** The
payload reports `remaining_percentage` against the *whole* context window, but
you never get to spend the whole window — [auto-compaction][compact] fires
while a buffer is still unused. A raw "42% left" reading is quietly
optimistic, and it is optimistic by a different amount on every model.

ferrisbar rescales against the space you can actually spend. It subtracts the
auto-compaction buffer (16.5% by default, or exactly what you tell it via
[`CLAUDE_CODE_AUTO_COMPACT_WINDOW`](#-configuration)) and reports the rest, so
`100%` means *"you are at the compaction floor"* rather than *"the window is
literally empty."* When the bar goes red you have a few messages left to land
the plane — not zero.

The rest follows from wanting that on screen during every single render:

|                    | Shell-script statusline | ferrisbar                |
| ------------------ | ----------------------- | ------------------------ |
| Cost per render    | fork + interpreter      | one static binary        |
| Bad/partial JSON   | usually a stack trace   | degrades to a short line |
| Current task shown | rarely                  | yes, from Claude's tasks |
| Runtime deps       | [jq], python, bash…     | none                     |

[compact]: https://docs.claude.com/en/docs/claude-code/costs
[jq]: https://jqlang.github.io/jq/

## 📦 Installation

Every route needs a Rust toolchain, and ferrisbar builds on **Rust 1.85.1 or
newer** — a floor CI re-checks on every commit by running the whole test suite
against that exact toolchain, so a stale toolchain fails loudly rather than
mysteriously. The usual way, which drops the binary at
`~/.cargo/bin/ferrisbar`:

```bash
cargo install ferrisbar
```

No `cargo` yet? [rustup](https://rustup.rs) sets up the whole toolchain in one
step, and the [CI workflow](.github/workflows/ci.yml) shows exactly which
versions are exercised.

<details>
<summary><b>Other installation routes</b></summary>

<br>

**Straight from `main`**, if you want changes before they are released:

```bash
cargo install --git https://github.com/kerryhatcher/ferrisbar
```

**From a local clone**, which is also what you want for
[hacking on it](CONTRIBUTING.md):

```bash
git clone https://github.com/kerryhatcher/ferrisbar.git
cd ferrisbar
cargo install --path .
```

**Pinned to an exact version**, using any tag from
[the releases page](https://github.com/kerryhatcher/ferrisbar/releases):

```bash
cargo install ferrisbar --version 0.2.0
```

Prebuilt binaries for Linux, macOS, and Windows are attached to
[every release](https://github.com/kerryhatcher/ferrisbar/releases/latest) if
you would rather not compile anything.

</details>

Verify the binary before wiring it into anything:

```bash
echo '{"model":{"display_name":"Claude"},"workspace":{"current_dir":"/tmp"}}' \
  | ferrisbar
```

That prints `tmp │ Claude`, dimmed. Claude Code sends a far richer payload at
runtime — see [the input contract](#-reference-the-input-contract).

## 🛠 Usage

ferrisbar has exactly two modes: wire itself up, or render a line.

### Wiring it into Claude Code

```bash
ferrisbar setup             # writes ~/.claude/settings.json
ferrisbar setup --project   # writes ./.claude/settings.local.json
```

Either command points `statusLine.command` at the binary's absolute path and
rewrites nothing else — every other key in the file survives, and the file is
created if it does not exist. Use `--project` to enable ferrisbar in one
repository without touching your user-level
[settings](https://docs.claude.com/en/docs/claude-code/settings).

Prefer to edit the settings yourself? It is one key:

```json
{
  "statusLine": {
    "type": "command",
    "command": "/home/you/.cargo/bin/ferrisbar"
  }
}
```

### Rendering a line

With no arguments, ferrisbar reads one [JSON](https://www.json.org) payload on
stdin and writes one statusline to stdout. That is the entire contract, which
makes it easy to inspect by hand:

```bash
echo '{
  "model": {"display_name": "Opus 5"},
  "workspace": {"current_dir": "/home/you/projects/ferrisbar"},
  "session_id": "abc123",
  "context_window": {"remaining_percentage": 41.55, "total_tokens": 1000000},
  "cost": {"total_cost_usd": 0.42}
}' | ferrisbar
```

Segments appear in this order, and each one disappears when it has nothing to
say — the directory's git branch and both cost chips are read straight off the
filesystem, not from the payload above, so they show up too when there is a
repo and a cache to read from:

```text
ferrisbar │ main │ Wiring up the release pipeline │ Opus 5 │ ███████░░░ 70% │ $0.42
    ↑        ↑              ↑                          ↑          ↑           ↑
directory  branch      active task                   model   context gauge  session cost
```

A second line, when the daily-cost cache has data, adds today's total across
every session with a per-model split:

```text
$4.81 today (Sonnet $3 · Opus $2) │ repo $1
```

## 🧰 Configuration

ferrisbar reads an optional TOML config file, creating it with the defaults
below the first time it runs. Environment variables override anything set
in the file.

### Where things live

| | Linux | macOS | Windows |
|---|---|---|---|
| Config | `$XDG_CONFIG_HOME/ferrisbar/config.toml`, else `~/.config/ferrisbar/config.toml` | `~/Library/Application Support/ferrisbar/config.toml` | `%APPDATA%\ferrisbar\config.toml` |
| Log | `$XDG_DATA_HOME/ferrisbar/logs/`, else `~/.local/share/ferrisbar/logs/` | `~/Library/Application Support/ferrisbar/logs/` | `%LOCALAPPDATA%\ferrisbar\logs\` |

### The config file

```toml
[log]
enabled        = true
level          = "warn"    # "off" | "warn" | "debug"
path           = ""        # "" = <data dir>/logs/ferrisbar.jsonl
max_size_bytes = 1048576   # rotate at 1 MiB
max_archives   = 7         # keep .1.gz … .7.gz

[claude]
config_dir          = ""   # "" = $CLAUDE_CONFIG_DIR, else ~/.claude
auto_compact_window = 0    # 0 = use the built-in 16.5% buffer

[display]
bar_width          = 10
threshold_yellow   = 50
threshold_orange   = 65
threshold_critical = 80
show_task          = true

[cost]
show_session      = true
show_daily        = true
ttl_seconds       = 90
breakdown_min_usd = 0.005

[budget]
enabled      = false
weekly_usd   = 100.0
workdays     = 5
session_usd  = 5.0
block5h_usd  = 15.0
mode         = "auto"
weekly_reset_day        = "mon"
weekly_reset_time       = "00:00"
weekly_reset_utc_offset = "+00:00"
bar_width    = 6
show_session = true
show_daily   = true
show_weekly  = true
show_monthly = true
show_block5h = true

[analytics]
enabled      = false
```

A relative `log.path` resolves against the data directory, not the
directory you happen to be in.

`threshold_yellow`, `threshold_orange`, and `threshold_critical` must be
strictly increasing; if they are not, all three fall back to the defaults
above. `bar_width` clamps to `1..=100` when it parses as a value in `0..=255`;
an integer outside that range (negative, or above 255) falls back to the
default of `10` instead. `show_task` set to `false` hides the active-task
segment entirely.

`cost.show_session` shows Claude Code's own running cost for the current
session (`cost.total_cost_usd` on stdin) right after the context gauge —
free, no parsing, omitted whenever the gauge itself is. `cost.show_daily`
adds a second line with today's total across every session, plus a
per-model split, estimated from your local transcripts under
`$CLAUDE_CONFIG_DIR/projects/**/*.jsonl` and a bundled Anthropic pricing
table — this is an estimate, not a billing figure. Computing that total
means walking every transcript, which is too slow to redo on every render,
so it is cached and refreshed by a short-lived detached background process;
`ttl_seconds` controls how stale that cache may get before a refresh fires
(`0` disables the daily line and its background process entirely).
`breakdown_min_usd` folds per-model entries under that amount into the total
without listing them.

`[budget]` adds a third line: a mini progress bar per window, colored by the
same yellow/orange/critical thresholds as the context gauge, showing how much
of a $ limit you've spent. It's **off by default** (`enabled = false`) —
`weekly_usd` and the rest are placeholders, not your real plan limits, until
you set them. `weekly_usd` is the anchor: `daily = weekly_usd / workdays` and
`monthly = weekly_usd × 4` derive from it automatically, so raising your
weekly number raises daily and monthly too. In `mode = "usage"` the day bar
is instead dynamic: the month's remaining budget (`monthly` minus month-to-date
spend, not counting today) split evenly across the days left in the UTC month,
today included. Late in the month the day limit therefore tracks what is left,
and on the last day it is the full remainder. The week bar is dynamic too: its
limit is this week's spend so far plus the day budget times the days left in
the week, with the week cut short at the month's end. So a month that ends on
a Monday gives that Monday the whole remainder, and the week shrinks by a day
each day after. Other modes keep the fixed `weekly_usd / workdays` and
`weekly_usd`. `session_usd` and `block5h_usd`
are set independently since neither is a natural fraction of a week —
`block5h_usd` in particular is worth setting to match your actual Claude plan
limit, since the rolling 5-hour window it tracks is the one that predicts
"you're about to get rate-limited," not just "you're spending money." Each
window has its own `show_*` toggle; the daily/weekly/monthly/block5h bars
share the daily-cost cache above, so they're subject to the same `ttl_seconds`
and appear only once that cache has a same-day value to show. `bar_width` sets
the width of each mini bar, independent of `display.bar_width`.

#### Plan limits and calibrating budgets

Claude Pro/Max limits are percentages of an undisclosed allowance, not dollar
caps. When Claude Code passes `rate_limits` (subscribers only, after the
session's first API response), ferrisbar draws the `5h` and `wk` bars from
those real percentages, so they match `/usage` with nothing to calibrate.
`mode` picks how the budget line behaves:

- `mode = "auto"` (the default) uses plan percentages where Claude Code
  reports them and dollar bars otherwise. API-key users and anyone without
  that data get the dollar bars.
- `mode = "subscription"` is for Pro/Max. It shows only the plan's `5h` and
  `wk` percentages and hides the dollar windows (`sess`, `day`, `mo`), since
  those figures are estimates rather than plan quota.
- `mode = "usage"` is for pay-for-usage (Enterprise/API) billing. It shows
  only the `day`, `wk` and `mo` dollar bars. The `sess` and `5h` windows are
  hidden even when their `show_*` toggles are on, and any plan percentages in
  the payload are ignored.

The older `plan_limits` boolean still works when `mode` is absent: `false`
means `usage` and `true` means `auto`. An explicit `mode` always wins.

Claude Code reports no per-model meters (such as the separate Fable one), so
ferrisbar has none either.

The dollar bars are only a proxy, so calibrate them against `/usage`: divide
what ferrisbar shows you've spent in the current window by the percentage
`/usage` reports. If `$40.50` is `81%`, the limit is about `$50`, so set
`weekly_usd = 50`. Do the same for `block5h_usd`.

The dollar weekly window starts at `weekly_reset_day` / `weekly_reset_time` in
`weekly_reset_utc_offset`; the default is Monday 00:00 UTC. To match a plan
that resets Thursday 4am US Eastern (`/usage` shows e.g. "Resets Nov 19, 4am"):

```toml
weekly_reset_day        = "thu"
weekly_reset_time       = "04:00"
weekly_reset_utc_offset = "-05:00"   # "-04:00" while daylight saving applies
```

The offset is fixed, with no timezone database, so update it when DST flips.
Only the weekly window moves: daily and monthly stay on the UTC calendar, and
the dollar `5h` bar is always the trailing five hours, which only approximates
a plan session that resets at a fixed time. The percentage bars have neither
limitation. Because the cache refreshes every `ttl_seconds`, a bar can lag a
reset by up to that long.

If ferrisbar finds transcript usage for a model it has no price for, that
usage counts as `$0` and a warning (`unpriced_model`) is written to the log.

`[analytics]` is **off by default** and, unlike every other config block,
has no effect at all unless ferrisbar was built with the optional
`analytics` Cargo feature (`cargo build --features analytics`) — a
pure-Rust embedded datastore is not part of the default build. When both
the feature and `enabled = true` are set, the same background refresh
that computes the daily-cost chip also resolves each transcript record's
git repository (its `origin` remote, normalized, or the repo's own
folder name when there is no remote) and records that day's cost and
token totals per repo and model to `<data dir>/analytics.redb`. There is
no separate toggle for the statusline itself: enabling analytics also
appends today's total for the *current* repo to the daily-cost line —
`repo $1` (or `repo $0.60` below a dollar) — whenever that repo has a positive tracked total for today;
it stays absent otherwise, including while `enabled = true` but no data
has been recorded yet. The `ferrisbar report` subcommand reads that
store:

```bash
ferrisbar report                              # this repo, full history, JSON
ferrisbar report --repo remote:github.com/org/name
ferrisbar report --from 2026-08-01 --to 2026-08-31 --format csv
ferrisbar report --all                        # one summary row per tracked repo
```

Recording only ever looks at the current and previous UTC day — there is
no backfill of history from before the feature was enabled, and no
cross-machine merging of separate `analytics.redb` files.

### The heykerry line

heykerry is a Slack watcher that writes a small `statusline.json` file.
ferrisbar can show it as one extra line at the bottom: the latest alert, or a
warning that the watcher is unhealthy. It needs a heykerry release that
writes `statusline.json` (format version 1), and it is off by default.

```toml
[heykerry]
enabled = true
path    = ""   # an absolute path; empty means ~/.local/state/heykerry/statusline.json
```

`path` must be absolute (a leading `~` is not expanded). Only a regular file
under 64 KiB is read. On Unix the file is opened non-blocking and the
regular-file check is repeated on the open handle, so a FIFO swapped in at the
last moment cannot stall a render; other platforms keep the narrow window
between the check and the open.

The line shows any of these, joined with `│` when more than one applies, or
nothing:

- **An alert**, bold, for five minutes after it arrives:
  `★ Alex Smith · DM · 1m`. The age is how long ago the alert came in.
- **Yellow `heykerry: <reason>`** when the watcher reports a problem or has
  not polled successfully for three intervals.
- **Red `heykerry: down (last seen 12m ago)`** when the watcher's heartbeat is
  more than five minutes old. If the watcher recorded why it stopped, the
  reason comes first: `down (stopped, last seen 12m ago)`. The writer's reason
  keys are `stopped` (clean shutdown), `crash:<name>`, `auth:<code>` and
  `unreachable`.

The line stays down until the watcher restarts, or `heykerry service
uninstall` removes the file. To clear it by hand, delete the status file or set
`enabled = false`.

A missing file, or `enabled = false`, adds no line. With no `HOME` and an
empty `path` there is nothing to read, so there is no line and no diagnostic
(by design). A file that is present but cannot be read or parsed, is too large,
is not a regular file, has a missing or unsupported `version`, or a `path` that
is not absolute also adds no line; ferrisbar logs a
`heykerry_status_unreadable` warning instead and the rest of the statusline
renders as usual.

### The log

One JSON object per line, at `<data dir>/logs/ferrisbar.jsonl`:

```json
{"ts":1753467296123,"level":"warn","event":"stdin_parse_failed","session_id":"abc123","msg":"expected value at line 1 column 1"}
```

`ts` is epoch milliseconds. At the default `warn` level ferrisbar logs only
when something degrades — a statusline that renders correctly writes
nothing — so **any content in this file is a signal**. Set `level = "debug"`
to add one line per render while troubleshooting.

The file rotates at `max_size_bytes` into `ferrisbar.jsonl.1.gz` through
`.7.gz`, oldest dropped.

### Environment variables

Each overrides its config-file counterpart.

| Variable | Overrides | Notes |
|---|---|---|
| `CLAUDE_CONFIG_DIR` | `claude.config_dir` | Where Claude Code keeps its per-session task files, which is how the active task is found. |
| `CLAUDE_CODE_AUTO_COMPACT_WINDOW` | `claude.auto_compact_window` | Token count at which [auto-compaction][compact] fires. Overrides when set to a positive number; `0`, a negative value, or a string that doesn't parse as a number all defer to the config file. |
| `FERRISBAR_LOG_PATH` | `log.path` | Log to somewhere else for one session. |
| `FERRISBAR_LOG_LEVEL` | `log.level` | Turn logging up without editing the file. |
| `FERRISBAR_COST_TTL_SECONDS` | `cost.ttl_seconds` | Silence the daily-cost line (and its background refresh) for one session without editing the file — set to `0`. |
| `FERRISBAR_CAPTURE_PAYLOAD` | *(none)* | Debug aid: write the raw JSON Claude Code sent on stdin to this file (overwritten each render). Use it to see exactly which fields, such as rate limits, your plan exposes. |

With the default thresholds above, the gauge maps how much of your *usable*
window is spent as follows; custom threshold values replace these
boundaries:

| Used | Color | Extra |
| ---- | ----- | ----- |
| 0–49% | green | — |
| 50–64% | yellow | — |
| 65–79% | orange | — |
| 80–100% | red | blinking, prefixed with 💀 |

Colors are plain [ANSI SGR](https://en.wikipedia.org/wiki/ANSI_escape_code)
codes, so your terminal theme decides the exact shades.

## 🧾 Reference: the input contract

Claude Code invokes the `statusLine` command once per render, writes a JSON
object to its stdin, and prints whatever comes back on stdout. The
[design notes](docs/superpowers/specs/) in this repository record the full
contract and the reasoning behind it.

<details>
<summary><b>Fields ferrisbar reads (everything else is ignored)</b></summary>

<br>

| Field | Type | Used for |
| ----- | ---- | -------- |
| `model.display_name` | string | The model segment. Falls back to `Claude`. |
| `workspace.current_dir` | string | The directory segment, basename only. Falls back to the process working directory. |
| `session_id` | string | Locating the per-session task file under `$CLAUDE_CONFIG_DIR`, to find the active task. |
| `context_window.remaining_percentage` | number | The gauge. Omit it and the gauge is omitted. |
| `context_window.total_tokens` | number | Turning `CLAUDE_CODE_AUTO_COMPACT_WINDOW` into a percentage. |
| `cost.total_cost_usd` | number | The session-cost chip next to the gauge. |
| `rate_limits.five_hour.used_percentage`, `rate_limits.seven_day.used_percentage` | number | The `5h` and `wk` budget bars, in place of dollar bars (see `plan_limits`). |

Every field is optional, and every field is parsed leniently by
[serde](https://serde.rs): a value of the wrong type is treated as absent
rather than failing the whole document, so an upstream schema change costs you
one segment instead of your statusline. If stdin is not valid JSON at all,
ferrisbar prints nothing and exits `0`.

</details>

## 🤝 Contributing

Pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) has the full
setup, but the short version is that [`just`](https://github.com/casey/just)
runs locally exactly what
[CI](https://github.com/kerryhatcher/ferrisbar/actions) runs:

```bash
just ci     # fmt, clippy, tests, audit, msrv, deny, trivy, vet, geiger
cargo test  # just the 62-test suite, if that is all you need
```

Every commit follows [Conventional Commits](https://www.conventionalcommits.org)
so that [release-please](https://github.com/googleapis/release-please) can cut
releases on its own. Participation is governed by our
[Code of Conduct](CODE_OF_CONDUCT.md).

## 💬 Getting help

- **Something is broken** — open an
  [issue](https://github.com/kerryhatcher/ferrisbar/issues/new).
- **A question, or an idea you want to talk through** —
  [Discussions](https://github.com/kerryhatcher/ferrisbar/discussions) is the
  low-stakes place for it.
- **You found a security problem** — please do *not* open a public issue.
  [SECURITY.md](SECURITY.md) has the private reporting path.
- **You want to see what is in flight** — the
  [open pull requests](https://github.com/kerryhatcher/ferrisbar/pulls) and the
  [changelog](https://github.com/kerryhatcher/ferrisbar/releases) are the
  fastest read.

## 📄 License

Dual-licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT license](LICENSE-MIT)

at your option — the [standard arrangement](https://rust-lang.github.io/api-guidelines/necessities.html)
in the Rust ecosystem. Unless you state otherwise, any contribution you
intentionally submit for inclusion in this work shall be dual-licensed as
above, with no additional terms.

## 🙏 Acknowledgements

- [Claude Code](https://claude.com/claude-code), for shipping a statusline hook
  simple enough that a thousand-line binary is a complete implementation of it.
- [serde](https://serde.rs) and
  [serde_json](https://github.com/serde-rs/json), which are the entire runtime
  dependency tree.
- [release-please](https://github.com/googleapis/release-please),
  [cargo-deny](https://github.com/EmbarkStudios/cargo-deny),
  [cargo-vet](https://github.com/mozilla/cargo-vet), and
  [cargo-audit](https://github.com/rustsec/rustsec), which between them make a
  one-person project's release pipeline boring.
- [Ferris](https://rustacean.net), the Rust community's crab, for the name.
