use serde::de::DeserializeOwned;
use serde::Deserialize;

/// Deserializes a field as `None` instead of failing the whole document when
/// its value is present but has an unexpected JSON type (e.g. a number where
/// a string was expected). Missing keys and explicit `null` are still `None`
/// via serde's own `Option`/`#[serde(default)]` handling before this runs.
fn lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

#[derive(Deserialize, Default)]
pub struct Payload {
    #[serde(default, deserialize_with = "lenient_option")]
    pub model: Option<Model>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub workspace: Option<Workspace>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub session_id: Option<String>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub context_window: Option<ContextWindow>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub cost: Option<Cost>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub rate_limits: Option<RateLimits>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub effort: Option<Effort>,
}

/// claude.ai Pro/Max plan usage, which Claude Code passes only to
/// subscribers and only after the first API response. Each window may be
/// independently absent.
#[derive(Deserialize, Default)]
pub struct RateLimits {
    #[serde(default, deserialize_with = "lenient_option")]
    pub five_hour: Option<RateWindow>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub seven_day: Option<RateWindow>,
}

#[derive(Deserialize, Default)]
pub struct RateWindow {
    /// 0..=100 (may exceed 100 once over the limit).
    #[serde(default, deserialize_with = "lenient_option")]
    pub used_percentage: Option<f64>,
}

/// The plan's real usage percentages, already rounded and clamped for
/// display. `None` per window when the payload doesn't carry it.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PlanUsage {
    pub five_hour: Option<u8>,
    pub seven_day: Option<u8>,
}

#[derive(Deserialize, Default)]
pub struct Model {
    #[serde(default, deserialize_with = "lenient_option")]
    pub display_name: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct Workspace {
    #[serde(default, deserialize_with = "lenient_option")]
    pub current_dir: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct ContextWindow {
    #[serde(default, deserialize_with = "lenient_option")]
    pub remaining_percentage: Option<f64>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub total_tokens: Option<f64>,
}

#[derive(Deserialize, Default)]
pub struct Cost {
    #[serde(default, deserialize_with = "lenient_option")]
    pub total_cost_usd: Option<f64>,
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn pct_u8(window: Option<&RateWindow>) -> Option<u8> {
    let v = window?.used_percentage?;
    // NaN/negative are impossible from JSON but cheap to refuse.
    (v.is_finite() && v >= 0.0).then(|| v.round().min(255.0) as u8)
}

/// The `effort` object Claude Code includes in the statusline payload, e.g.
/// `{"effort":{"level":"medium"}}`. Documented at
/// <https://code.claude.com/docs/en/statusline>; absent when the model does
/// not support the effort parameter.
#[derive(Deserialize, Default)]
pub struct Effort {
    #[serde(default, deserialize_with = "lenient_option")]
    pub level: Option<String>,
}

impl Payload {
    pub fn plan_usage(&self) -> PlanUsage {
        let limits = self.rate_limits.as_ref();
        PlanUsage {
            five_hour: pct_u8(limits.and_then(|l| l.five_hour.as_ref())),
            seven_day: pct_u8(limits.and_then(|l| l.seven_day.as_ref())),
        }
    }

    pub fn model_name(&self) -> String {
        self.model
            .as_ref()
            .and_then(|m| m.display_name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Claude".to_string())
    }

    /// The session's reasoning effort level (e.g. "medium"), title-cased for
    /// display. `None` when absent, empty, or not a recognized string, so
    /// callers can omit the suffix entirely rather than render "- ".
    pub fn effort_level(&self) -> Option<String> {
        self.effort
            .as_ref()
            .and_then(|e| e.level.as_ref())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut chars = s.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().collect::<String>() + chars.as_str()
                })
            })
    }

    pub fn cwd(&self, fallback: &str) -> String {
        self.workspace
            .as_ref()
            .and_then(|w| w.current_dir.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn session_id(&self) -> String {
        self.session_id.clone().unwrap_or_default()
    }

    pub fn remaining_percentage(&self) -> Option<f64> {
        self.context_window
            .as_ref()
            .and_then(|c| c.remaining_percentage)
    }

    pub fn total_tokens(&self) -> f64 {
        self.context_window
            .as_ref()
            .and_then(|c| c.total_tokens)
            .filter(|&t| t > 0.0)
            .unwrap_or(1_000_000.0)
    }

    /// Claude Code's own running total for the current session, straight
    /// from the payload — no transcript parsing needed. `None` when absent
    /// or negative (a negative cost is not a value Claude Code would ever
    /// legitimately send, so treated as missing rather than rendered).
    /// `-0.0` is normalized to `0.0` so it can't render as `-$0.00` — unlike
    /// a negative or an out-of-range value (which `serde_json` already
    /// rejects at parse time, degrading the whole payload rather than just
    /// this field), `-0.0` parses as a legitimate, in-range f64.
    pub fn session_cost_usd(&self) -> Option<f64> {
        self.cost
            .as_ref()
            .and_then(|c| c.total_cost_usd)
            .filter(|&v| v >= 0.0)
            .map(|v| if v == 0.0 { 0.0 } else { v })
    }
}

#[cfg(test)]
// These tests assert against exact literal fallback constants and
// JSON-literal pass-through values (not accumulated float arithmetic),
// so exact equality is the correct check, not a fuzzy comparison.
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn effort_level_title_cases_the_raw_value() {
        let payload: Payload = serde_json::from_str(r#"{"effort":{"level":"medium"}}"#).unwrap();
        assert_eq!(payload.effort_level(), Some("Medium".to_string()));
    }

    #[test]
    fn effort_level_none_when_missing() {
        let payload: Payload = serde_json::from_str("{}").unwrap();
        assert_eq!(payload.effort_level(), None);
    }

    #[test]
    fn effort_level_none_when_empty_string() {
        let payload: Payload = serde_json::from_str(r#"{"effort":{"level":""}}"#).unwrap();
        assert_eq!(payload.effort_level(), None);
    }

    #[test]
    fn effort_level_none_when_wrong_type() {
        let payload: Payload = serde_json::from_str(r#"{"effort":"not an object"}"#).unwrap();
        assert_eq!(payload.effort_level(), None);
    }

    #[test]
    fn model_name_defaults_to_claude_when_missing() {
        let payload: Payload = serde_json::from_str("{}").unwrap();
        assert_eq!(payload.model_name(), "Claude");
    }

    #[test]
    fn model_name_defaults_to_claude_when_empty_string() {
        let payload: Payload = serde_json::from_str(r#"{"model":{"display_name":""}}"#).unwrap();
        assert_eq!(payload.model_name(), "Claude");
    }

    #[test]
    fn model_name_uses_display_name_when_present() {
        let payload: Payload =
            serde_json::from_str(r#"{"model":{"display_name":"Sonnet"}}"#).unwrap();
        assert_eq!(payload.model_name(), "Sonnet");
    }

    #[test]
    fn cwd_falls_back_when_missing() {
        let payload: Payload = serde_json::from_str("{}").unwrap();
        assert_eq!(payload.cwd("/fallback"), "/fallback");
    }

    #[test]
    fn cwd_uses_workspace_current_dir_when_present() {
        let payload: Payload =
            serde_json::from_str(r#"{"workspace":{"current_dir":"/tmp/foo"}}"#).unwrap();
        assert_eq!(payload.cwd("/fallback"), "/tmp/foo");
    }

    #[test]
    fn session_id_defaults_to_empty_string() {
        let payload: Payload = serde_json::from_str("{}").unwrap();
        assert_eq!(payload.session_id(), "");
    }

    #[test]
    fn remaining_percentage_none_when_missing() {
        let payload: Payload = serde_json::from_str("{}").unwrap();
        assert_eq!(payload.remaining_percentage(), None);
    }

    #[test]
    fn remaining_percentage_present() {
        let payload: Payload =
            serde_json::from_str(r#"{"context_window":{"remaining_percentage":42.5}}"#).unwrap();
        assert_eq!(payload.remaining_percentage(), Some(42.5));
    }

    #[test]
    fn total_tokens_defaults_to_one_million() {
        let payload: Payload = serde_json::from_str("{}").unwrap();
        assert_eq!(payload.total_tokens(), 1_000_000.0);
    }

    #[test]
    fn total_tokens_uses_value_when_present() {
        let payload: Payload =
            serde_json::from_str(r#"{"context_window":{"total_tokens":50000}}"#).unwrap();
        assert_eq!(payload.total_tokens(), 50_000.0);
    }

    #[test]
    fn total_tokens_falls_back_when_zero() {
        let payload: Payload =
            serde_json::from_str(r#"{"context_window":{"total_tokens":0}}"#).unwrap();
        assert_eq!(payload.total_tokens(), 1_000_000.0);
    }

    #[test]
    fn other_top_level_fields_survive_when_session_id_has_wrong_type() {
        let payload: Payload = serde_json::from_str(
            r#"{"model":{"display_name":"Sonnet"},"workspace":{"current_dir":"/tmp/foo"},"session_id":123}"#,
        )
        .unwrap();
        assert_eq!(payload.model_name(), "Sonnet");
        assert_eq!(payload.cwd("/fallback"), "/tmp/foo");
        assert_eq!(payload.session_id(), "");
    }

    #[test]
    fn other_top_level_fields_survive_when_context_window_has_wrong_type() {
        let payload: Payload = serde_json::from_str(
            r#"{"model":{"display_name":"Sonnet"},"context_window":"not an object"}"#,
        )
        .unwrap();
        assert_eq!(payload.model_name(), "Sonnet");
        assert_eq!(payload.remaining_percentage(), None);
    }

    #[test]
    fn total_tokens_wrong_type_falls_back_but_remaining_percentage_still_parses() {
        let payload: Payload = serde_json::from_str(
            r#"{"context_window":{"remaining_percentage":42.5,"total_tokens":"oops"}}"#,
        )
        .unwrap();
        assert_eq!(payload.remaining_percentage(), Some(42.5));
        assert_eq!(payload.total_tokens(), 1_000_000.0);
    }

    #[test]
    fn plan_usage_reads_both_windows_rounded() {
        let payload: Payload = serde_json::from_str(
            r#"{"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":1},
                "seven_day":{"used_percentage":81.2}}}"#,
        )
        .unwrap();
        let u = payload.plan_usage();
        assert_eq!(u.five_hour, Some(24));
        assert_eq!(u.seven_day, Some(81));
    }

    #[test]
    fn plan_usage_absent_or_malformed_is_none() {
        for raw in [
            "{}",
            r#"{"rate_limits":"x"}"#,
            r#"{"rate_limits":{"five_hour":{"used_percentage":"high"}}}"#,
            r#"{"rate_limits":{"seven_day":{"used_percentage":-3}}}"#,
        ] {
            let payload: Payload = serde_json::from_str(raw).unwrap();
            assert_eq!(payload.plan_usage(), PlanUsage::default(), "{raw}");
        }
    }

    #[test]
    fn session_cost_usd_none_when_missing() {
        let payload: Payload = serde_json::from_str("{}").unwrap();
        assert_eq!(payload.session_cost_usd(), None);
    }

    #[test]
    fn session_cost_usd_present() {
        let payload: Payload =
            serde_json::from_str(r#"{"cost":{"total_cost_usd":0.4213}}"#).unwrap();
        assert_eq!(payload.session_cost_usd(), Some(0.4213));
    }

    #[test]
    fn session_cost_usd_negative_treated_as_missing() {
        let payload: Payload = serde_json::from_str(r#"{"cost":{"total_cost_usd":-1.0}}"#).unwrap();
        assert_eq!(payload.session_cost_usd(), None);
    }

    #[test]
    fn session_cost_usd_out_of_range_literal_fails_the_whole_parse() {
        // serde_json rejects an f64 literal that overflows to infinity as a
        // parse error rather than silently producing `inf` — so `main`'s
        // existing "malformed JSON prints nothing" path is what protects
        // this field, not a filter inside `session_cost_usd` itself.
        let result: Result<Payload, _> =
            serde_json::from_str(r#"{"cost":{"total_cost_usd":1e400}}"#);
        assert!(result.is_err());
    }

    #[test]
    fn session_cost_usd_negative_zero_normalizes_to_positive_zero() {
        let payload: Payload = serde_json::from_str(r#"{"cost":{"total_cost_usd":-0.0}}"#).unwrap();
        let cost = payload.session_cost_usd().unwrap();
        assert_eq!(cost, 0.0);
        assert!(!cost.is_sign_negative(), "must not render as -$0.00");
    }

    #[test]
    fn session_cost_usd_wrong_type_falls_back_but_other_fields_still_parse() {
        let payload: Payload =
            serde_json::from_str(r#"{"model":{"display_name":"Sonnet"},"cost":"not an object"}"#)
                .unwrap();
        assert_eq!(payload.model_name(), "Sonnet");
        assert_eq!(payload.session_cost_usd(), None);
    }

    #[test]
    fn display_name_wrong_type_falls_back_but_workspace_still_parses() {
        let payload: Payload = serde_json::from_str(
            r#"{"model":{"display_name":123},"workspace":{"current_dir":"/tmp/foo"}}"#,
        )
        .unwrap();
        assert_eq!(payload.model_name(), "Claude");
        assert_eq!(payload.cwd("/fallback"), "/tmp/foo");
    }
}
