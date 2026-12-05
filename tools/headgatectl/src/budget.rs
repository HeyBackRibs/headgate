use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

const FAST_REVIEW_MAX_DIFF_LINES: usize = 3_000;
const LARGE_FRONTEND_FAST_REVIEW_MAX_DIFF_LINES: usize = 12_000;
const LARGE_FRONTEND_FAST_REVIEW_MAX_FILES: usize = 100;
const FRONTEND_STANDARD_TURNS: u32 = 30;
const FRONTEND_STANDARD_TOKEN_BUDGET: u32 = 80_000;
const FRONTEND_STANDARD_ESTIMATED_COST_USD: &str = "0.45";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BudgetInput {
    pub mode: String,
    pub risk_tier: String,
    pub review_files: usize,
    pub skipped_files: usize,
    pub security_files: usize,
    pub diff_lines: usize,
    pub has_go: bool,
    pub has_frontend: bool,
    pub resolved_features: String,
    /// Floor for the complexity decision (slice 2 route escalation): "standard" forces the deep
    /// route when the finding registry carries open current-head critical/high blockers, or is
    /// degraded/failed — the fast route cannot express carried ledger entries. Never lowers; skip
    /// and gate-replay modes are unaffected (decided before the floor applies). Empty = no floor.
    pub min_complexity: String,
    pub provider: String,
    pub model_override: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BudgetPlan {
    pub budget_mode: String,
    pub provider: String,
    pub should_review: bool,
    pub review_route: String,
    pub complexity: String,
    pub model: String,
    pub turns: u32,
    pub token_budget: u32,
    pub estimated_cost_usd: String,
    pub latency_budget_seconds: u32,
    pub review_timeout_minutes: u32,
    pub ledger: String,
    pub routing_reasons: Vec<String>,
}

impl BudgetPlan {
    pub fn outputs(&self) -> Vec<(String, String)> {
        vec![
            ("budget_mode".to_string(), self.budget_mode.clone()),
            ("provider".to_string(), self.provider.clone()),
            ("should_review".to_string(), self.should_review.to_string()),
            ("review_route".to_string(), self.review_route.clone()),
            ("complexity".to_string(), self.complexity.clone()),
            ("model".to_string(), self.model.clone()),
            ("turns".to_string(), self.turns.to_string()),
            ("token_budget".to_string(), self.token_budget.to_string()),
            (
                "estimated_cost_usd".to_string(),
                self.estimated_cost_usd.clone(),
            ),
            (
                "latency_budget_seconds".to_string(),
                self.latency_budget_seconds.to_string(),
            ),
            (
                "review_timeout_minutes".to_string(),
                self.review_timeout_minutes.to_string(),
            ),
            ("ledger".to_string(), self.ledger.clone()),
            (
                "routing_reasons".to_string(),
                self.routing_reasons.join(","),
            ),
        ]
    }

    pub fn to_json(&self) -> Result<String, BudgetError> {
        serde_json::to_string_pretty(self).map_err(BudgetError::Encode)
    }
}

#[derive(Debug)]
pub enum BudgetError {
    InvalidMode(String),
    InvalidProvider(String),
    InvalidFeatures(serde_json::Error),
    Encode(serde_json::Error),
}

impl fmt::Display for BudgetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMode(mode) => write!(
                formatter,
                "invalid budget mode '{mode}'; expected gate, gate-replay, or audit"
            ),
            Self::InvalidProvider(provider) => write!(
                formatter,
                "invalid provider '{provider}'; expected anthropic, xai, or openai-compatible"
            ),
            Self::InvalidFeatures(err) => write!(formatter, "invalid resolved feature JSON: {err}"),
            Self::Encode(err) => write!(formatter, "failed to encode budget plan: {err}"),
        }
    }
}

impl std::error::Error for BudgetError {}

pub fn plan_budget(input: BudgetInput) -> Result<BudgetPlan, BudgetError> {
    let mode = normalize_mode(&input.mode)?;
    let provider = normalize_provider(&input.provider)?;
    let model_override = input.model_override.trim();
    let features = parse_features(&input.resolved_features)?;
    let effective_mode = mode;
    let security_required = feature_value(&features, "security") == "required";
    let exhaustive_ledger = feature_value(&features, "exhaustive_ledger") == "on";

    if input.review_files == 0 {
        return Ok(BudgetPlan {
            budget_mode: effective_mode.to_string(),
            provider: provider.to_string(),
            should_review: false,
            review_route: "skip".to_string(),
            complexity: "skip".to_string(),
            model: "none".to_string(),
            turns: 0,
            token_budget: 0,
            estimated_cost_usd: "0.00".to_string(),
            latency_budget_seconds: 0,
            review_timeout_minutes: 0,
            ledger: "none".to_string(),
            routing_reasons: vec!["no_reviewable_files".to_string()],
        });
    }

    let mut reasons = vec![
        format!("risk:{}", normalize_risk(&input.risk_tier)),
        format!("diff_lines:{}", input.diff_lines),
        format!("review_files:{}", input.review_files),
        format!("security_files:{}", input.security_files),
        format!("provider:{provider}"),
    ];
    if input.has_go {
        reasons.push("file_type:go".to_string());
    }
    if input.has_frontend {
        reasons.push("file_type:frontend".to_string());
    }
    if security_required {
        reasons.push("policy:security_required".to_string());
    }

    if effective_mode == "gate-replay" {
        reasons.push("mode:gate_replay".to_string());
        return Ok(plan(
            effective_mode,
            provider,
            true,
            PlanSettings {
                route: "gate-replay",
                complexity: "replay",
                model: "none".to_string(),
                turns: 0,
                token_budget: 0,
                estimated_cost_usd: "0.00",
                latency_budget_seconds: 90,
                review_timeout_minutes: 2,
            },
            "replay",
            reasons,
        ));
    }

    let large_frontend_fast = qualifies_for_large_frontend_fast_lane(effective_mode, &input);
    let complexity = match effective_mode {
        "audit" => {
            reasons.push("mode:audit_full_ledger".to_string());
            if requires_deep(&input) {
                "complex"
            } else {
                "standard"
            }
        }
        _ if large_frontend_fast => "standard",
        _ if requires_deep(&input) => "complex",
        _ if normalize_risk(&input.risk_tier) == "R3" => "standard",
        _ if input.diff_lines < 200 && input.security_files == 0 && input.risk_tier != "R2" => {
            "trivial"
        }
        _ if input.diff_lines <= FAST_REVIEW_MAX_DIFF_LINES => "standard",
        _ => "complex",
    };

    let ledger = if effective_mode == "audit" || exhaustive_ledger {
        "full"
    } else {
        "concise"
    };
    let expanded_standard =
        effective_mode == "audit" || input.diff_lines >= 750 || input.review_files >= 8;
    let fast_3k_standard = effective_mode == "gate"
        && input.security_files == 0
        && input.has_go
        && !input.has_frontend
        && input.diff_lines <= FAST_REVIEW_MAX_DIFF_LINES;
    let fast_standard = fast_3k_standard || large_frontend_fast;
    if complexity == "standard" && fast_3k_standard && effective_mode != "audit" {
        reasons.push("budget:fast_3k_standard".to_string());
    } else if complexity == "standard" && large_frontend_fast {
        reasons.push("budget:large_frontend_fast_standard".to_string());
    } else if complexity == "standard"
        && expanded_standard
        && effective_mode != "audit"
        && !input.has_frontend
    {
        reasons.push("budget:expanded_standard".to_string());
    }

    // Route-escalation floor (slice 2): when the finding registry carries open current-head
    // critical/high blockers — or is degraded/failed — the review MUST take the deep route
    // (mirrors the submission guard's blocker predicate; rounds carrying only resolved or
    // non-blocking findings keep the cheap route). Applied after every fast-lane promotion
    // so it overrides them; never lowers complexity; skip/gate-replay decided earlier and
    // unaffected.
    let (complexity, fast_standard) = if input.min_complexity == "standard"
        && matches!(complexity, "trivial" | "standard")
        && (complexity == "trivial" || fast_standard)
    {
        reasons.push("registry:prior_findings_deep".to_string());
        ("standard", false)
    } else {
        (complexity, fast_standard)
    };

    Ok(match complexity {
        "trivial" => {
            let (model, cost) = resolve_model_and_cost(provider, "trivial", model_override);
            plan(
                effective_mode,
                provider,
                true,
                PlanSettings {
                    route: "trivial-review",
                    complexity: "trivial",
                    model,
                    turns: 8,
                    token_budget: 12_000,
                    estimated_cost_usd: cost,
                    latency_budget_seconds: 110,
                    review_timeout_minutes: 10,
                },
                ledger,
                reasons,
            )
        }
        "standard" => {
            let cost_tier = if fast_standard {
                "fast_standard"
            } else if input.has_frontend {
                "frontend_standard"
            } else if expanded_standard {
                "expanded_standard"
            } else {
                "base_standard"
            };
            let (model, cost) = resolve_model_and_cost(provider, cost_tier, model_override);
            plan(
                effective_mode,
                provider,
                true,
                PlanSettings {
                    route: if fast_standard {
                        "fast-review"
                    } else {
                        "standard-review"
                    },
                    complexity: if fast_standard {
                        "fast-standard"
                    } else {
                        "standard"
                    },
                    model,
                    turns: if fast_standard {
                        18
                    } else if input.has_frontend {
                        FRONTEND_STANDARD_TURNS
                    } else if expanded_standard {
                        20
                    } else {
                        15
                    },
                    token_budget: if fast_standard {
                        48_000
                    } else if input.has_frontend {
                        FRONTEND_STANDARD_TOKEN_BUDGET
                    } else if expanded_standard {
                        45_000
                    } else {
                        32_000
                    },
                    estimated_cost_usd: cost,
                    latency_budget_seconds: if fast_standard {
                        115
                    } else if input.has_frontend {
                        1_500
                    } else if expanded_standard {
                        1_200
                    } else {
                        900
                    },
                    review_timeout_minutes: if fast_standard {
                        10
                    } else if input.has_frontend {
                        28
                    } else if expanded_standard {
                        20
                    } else {
                        15
                    },
                },
                ledger,
                reasons,
            )
        }
        _ => {
            let (model, cost) = resolve_model_and_cost(provider, "complex", model_override);
            plan(
                effective_mode,
                provider,
                true,
                PlanSettings {
                    route: "deep-review",
                    complexity: "complex",
                    model,
                    turns: 60,
                    token_budget: 120_000,
                    estimated_cost_usd: cost,
                    latency_budget_seconds: 2_250,
                    review_timeout_minutes: 60,
                },
                ledger,
                reasons,
            )
        }
    })
}

struct PlanSettings {
    route: &'static str,
    complexity: &'static str,
    model: String,
    turns: u32,
    token_budget: u32,
    estimated_cost_usd: &'static str,
    latency_budget_seconds: u32,
    review_timeout_minutes: u32,
}

fn plan(
    mode: &str,
    provider: &str,
    should_review: bool,
    settings: PlanSettings,
    ledger: &str,
    routing_reasons: Vec<String>,
) -> BudgetPlan {
    BudgetPlan {
        budget_mode: mode.to_string(),
        provider: provider.to_string(),
        should_review,
        review_route: settings.route.to_string(),
        complexity: settings.complexity.to_string(),
        model: settings.model,
        turns: settings.turns,
        token_budget: settings.token_budget,
        estimated_cost_usd: settings.estimated_cost_usd.to_string(),
        latency_budget_seconds: settings.latency_budget_seconds,
        review_timeout_minutes: settings.review_timeout_minutes,
        ledger: ledger.to_string(),
        routing_reasons,
    }
}

fn resolve_model_and_cost(
    provider: &str,
    tier: &str,
    model_override: &str,
) -> (String, &'static str) {
    let (default_model, cost) = match (provider, tier) {
        ("xai", "trivial") => ("grok-4.3", "0.01"),
        ("xai", "fast_standard") => ("grok-4.3", "0.08"),
        ("xai", "frontend_standard") => ("grok-4.3", "0.25"),
        ("xai", "expanded_standard") => ("grok-4.3", "0.16"),
        ("xai", "base_standard") => ("grok-4.3", "0.12"),
        ("xai", "complex") => ("grok-4.7", "0.65"),
        ("openai-compatible", "trivial") => ("gpt-5.4", "0.02"),
        ("openai-compatible", "fast_standard") => ("gpt-5.4", "0.18"),
        ("openai-compatible", "frontend_standard") => ("gpt-5.4", "0.35"),
        ("openai-compatible", "expanded_standard") => ("gpt-5.4", "0.15"),
        ("openai-compatible", "base_standard") => ("gpt-5.4", "0.10"),
        ("openai-compatible", "complex") => ("gpt-5.4", "0.90"),
        (_, "trivial") => ("claude-sonnet-4-6", "0.02"),
        (_, "fast_standard") => ("claude-sonnet-4-6", "0.22"),
        (_, "frontend_standard") => ("claude-sonnet-4-6", FRONTEND_STANDARD_ESTIMATED_COST_USD),
        (_, "expanded_standard") => ("claude-sonnet-4-6", "0.18"),
        (_, "base_standard") => ("claude-sonnet-4-6", "0.12"),
        _ => ("claude-opus-4-6", "1.50"),
    };
    let model = if model_override.is_empty() {
        default_model.to_string()
    } else {
        model_override.to_string()
    };
    (model, cost)
}

fn normalize_provider(provider: &str) -> Result<&'static str, BudgetError> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "" | "anthropic" => Ok("anthropic"),
        "xai" => Ok("xai"),
        "openai-compatible" => Ok("openai-compatible"),
        _ => Err(BudgetError::InvalidProvider(provider.to_string())),
    }
}

fn requires_deep(input: &BudgetInput) -> bool {
    input.diff_lines > FAST_REVIEW_MAX_DIFF_LINES
}

fn qualifies_for_large_frontend_fast_lane(mode: &str, input: &BudgetInput) -> bool {
    mode == "gate"
        && input.security_files == 0
        && input.has_frontend
        && input.diff_lines > FAST_REVIEW_MAX_DIFF_LINES
        && input.diff_lines <= LARGE_FRONTEND_FAST_REVIEW_MAX_DIFF_LINES
        && input.review_files <= LARGE_FRONTEND_FAST_REVIEW_MAX_FILES
}

fn normalize_mode(mode: &str) -> Result<&'static str, BudgetError> {
    match mode.to_ascii_lowercase().as_str() {
        "gate" => Ok("gate"),
        "gate-replay" => Ok("gate-replay"),
        "audit" => Ok("audit"),
        _ => Err(BudgetError::InvalidMode(mode.to_string())),
    }
}

fn normalize_risk(risk_tier: &str) -> &str {
    match risk_tier {
        "R0" | "R1" | "R2" | "R3" => risk_tier,
        _ => "unclassified",
    }
}

fn parse_features(raw: &str) -> Result<Value, BudgetError> {
    if raw.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }

    serde_json::from_str(raw).map_err(BudgetError::InvalidFeatures)
}

fn feature_value(features: &Value, key: &str) -> String {
    features
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests_route_escalation {
    use super::*;

    fn base_input(diff_lines: usize, has_go: bool) -> BudgetInput {
        BudgetInput {
            mode: "gate".to_string(),
            risk_tier: "R1".to_string(),
            review_files: 3,
            skipped_files: 0,
            security_files: 0,
            diff_lines,
            has_go,
            has_frontend: false,
            resolved_features: "{}".to_string(),
            min_complexity: "standard".to_string(),
            provider: "anthropic".to_string(),
            model_override: String::new(),
        }
    }

    #[test]
    fn floor_escalates_trivial_and_fast_standard_to_deep_standard() {
        // trivial (small diff) -> standard deep route
        let plan = plan_budget(base_input(100, false)).unwrap();
        assert_eq!(plan.complexity, "standard");
        assert_eq!(plan.review_route, "standard-review");
        assert!(plan
            .routing_reasons
            .iter()
            .any(|r| r == "registry:prior_findings_deep"));
        // fast_3k_standard (go, <=3000 lines) -> deep standard
        let plan = plan_budget(base_input(2000, true)).unwrap();
        assert_eq!(plan.complexity, "standard");
        assert_eq!(plan.review_route, "standard-review");
    }

    #[test]
    fn floor_never_lowers_complex_and_is_inert_when_empty() {
        let mut input = base_input(20_000, false);
        input.min_complexity = "standard".to_string();
        let plan = plan_budget(input).unwrap();
        assert_eq!(plan.complexity, "complex");
        let mut input = base_input(100, false);
        input.min_complexity = String::new();
        let plan = plan_budget(input).unwrap();
        assert_eq!(plan.complexity, "trivial");
    }

    #[test]
    fn floor_does_not_touch_skip_mode() {
        let mut input = base_input(0, false);
        input.review_files = 0;
        input.min_complexity = "standard".to_string();
        let plan = plan_budget(input).unwrap();
        assert_eq!(plan.review_route, "skip");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_trivial_is_cost_bounded() {
        let plan = plan_budget(input("gate", "R1", 20, 1, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "trivial-review");
        assert_eq!(plan.model, "claude-sonnet-4-6");
        assert_eq!(plan.turns, 8);
        assert_eq!(plan.estimated_cost_usd, "0.02");
    }

    #[test]
    fn r2_go_gate_reviews_route_to_fast_lane_even_when_small() {
        let plan = plan_budget(input("gate", "R2", 100, 1, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "fast-review");
        assert_eq!(plan.complexity, "fast-standard");
        assert_eq!(plan.review_timeout_minutes, 10);
    }

    #[test]
    fn r3_go_gate_reviews_route_to_fast_lane_for_small_non_security_changes() {
        let plan = plan_budget(input("gate", "R3", 100, 1, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "fast-review");
        assert_eq!(plan.complexity, "fast-standard");
        assert!(plan.routing_reasons.contains(&"risk:R3".to_string()));
    }

    #[test]
    fn security_files_keep_main_review_standard() {
        let plan = plan_budget(input("gate", "R1", 60, 1, 1)).expect("plan should succeed");

        assert_eq!(plan.review_route, "standard-review");
        assert!(plan
            .routing_reasons
            .contains(&"policy:security_required".to_string()));
    }

    #[test]
    fn gate_replay_skips_model_budget() {
        let plan = plan_budget(input("gate-replay", "R2", 657, 5, 2)).expect("plan should succeed");

        assert!(plan.should_review);
        assert_eq!(plan.review_route, "gate-replay");
        assert_eq!(plan.complexity, "replay");
        assert_eq!(plan.model, "none");
        assert_eq!(plan.turns, 0);
        assert_eq!(plan.token_budget, 0);
        assert_eq!(plan.ledger, "replay");
        assert_eq!(plan.latency_budget_seconds, 90);
        assert!(plan
            .routing_reasons
            .contains(&"mode:gate_replay".to_string()));
    }

    #[test]
    fn audit_expands_standard_budget() {
        let plan = plan_budget(input("audit", "R1", 300, 3, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "standard-review");
        assert_eq!(plan.ledger, "full");
        assert_eq!(plan.turns, 20);
    }

    #[test]
    fn larger_go_gate_standard_reviews_use_fast_lane() {
        let plan = plan_budget(input("gate", "R2", 896, 8, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "fast-review");
        assert_eq!(plan.complexity, "fast-standard");
        assert_eq!(plan.turns, 18);
        assert_eq!(plan.token_budget, 48_000);
        assert_eq!(plan.estimated_cost_usd, "0.22");
        assert_eq!(plan.latency_budget_seconds, 115);
        assert_eq!(plan.review_timeout_minutes, 10);
        assert!(plan
            .routing_reasons
            .contains(&"budget:fast_3k_standard".to_string()));
    }

    #[test]
    fn three_thousand_line_gate_reviews_use_fast_standard_budget() {
        let plan = plan_budget(input("gate", "R2", 2_980, 1, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "fast-review");
        assert_eq!(plan.complexity, "fast-standard");
        assert_eq!(plan.model, "claude-sonnet-4-6");
        assert_eq!(plan.turns, 18);
        assert_eq!(plan.token_budget, 48_000);
        assert_eq!(plan.estimated_cost_usd, "0.22");
        assert_eq!(plan.latency_budget_seconds, 115);
        assert_eq!(plan.review_timeout_minutes, 10);
        assert!(plan
            .routing_reasons
            .contains(&"budget:fast_3k_standard".to_string()));
    }

    #[test]
    fn exact_three_thousand_line_gate_reviews_use_fast_standard_budget() {
        let plan = plan_budget(input("gate", "R3", 3_000, 50, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "fast-review");
        assert_eq!(plan.complexity, "fast-standard");
        assert_eq!(plan.latency_budget_seconds, 115);
    }

    #[test]
    fn above_three_thousand_lines_still_routes_to_deep() {
        let plan = plan_budget(input("gate", "R3", 3_001, 50, 0)).expect("plan should succeed");

        assert_eq!(plan.review_route, "deep-review");
        assert_eq!(plan.complexity, "complex");
        assert_eq!(plan.review_timeout_minutes, 60);
    }

    #[test]
    fn large_frontend_gate_reviews_use_fast_lane_when_non_security() {
        let mut input = input("gate", "R3", 11_791, 77, 0);
        input.has_go = false;
        input.has_frontend = true;

        let plan = plan_budget(input).expect("plan should succeed");

        assert_eq!(plan.review_route, "fast-review");
        assert_eq!(plan.complexity, "fast-standard");
        assert_eq!(plan.model, "claude-sonnet-4-6");
        assert_eq!(plan.turns, 18);
        assert_eq!(plan.token_budget, 48_000);
        assert_eq!(plan.latency_budget_seconds, 115);
        assert_eq!(plan.review_timeout_minutes, 10);
        assert!(plan
            .routing_reasons
            .contains(&"budget:large_frontend_fast_standard".to_string()));
    }

    #[test]
    fn large_frontend_security_reviews_stay_deep() {
        let mut input = input("gate", "R3", 11_791, 77, 1);
        input.has_go = false;
        input.has_frontend = true;

        let plan = plan_budget(input).expect("plan should succeed");

        assert_eq!(plan.review_route, "deep-review");
        assert_eq!(plan.complexity, "complex");
    }

    #[test]
    fn oversized_frontend_reviews_stay_deep() {
        let mut input = input("gate", "R3", 12_001, 77, 0);
        input.has_go = false;
        input.has_frontend = true;

        let plan = plan_budget(input).expect("plan should succeed");

        assert_eq!(plan.review_route, "deep-review");
        assert_eq!(plan.complexity, "complex");
    }

    #[test]
    fn frontend_expands_standard_budget() {
        let mut input = input("gate", "R2", 420, 3, 0);
        input.has_go = false;
        input.has_frontend = true;

        let plan = plan_budget(input).expect("plan should succeed");

        assert_eq!(plan.review_route, "standard-review");
        assert_eq!(plan.turns, FRONTEND_STANDARD_TURNS);
        assert_eq!(plan.token_budget, FRONTEND_STANDARD_TOKEN_BUDGET);
        assert_eq!(
            plan.estimated_cost_usd,
            FRONTEND_STANDARD_ESTIMATED_COST_USD
        );
        assert_eq!(plan.latency_budget_seconds, 1_500);
        assert!(plan
            .routing_reasons
            .contains(&"file_type:frontend".to_string()));
    }

    #[test]
    fn frontend_security_standard_budget_covers_large_security_frontend_shape() {
        let mut input = input("gate", "R3", 1_286, 55, 2);
        input.has_go = false;
        input.has_frontend = true;

        let plan = plan_budget(input).expect("plan should succeed");

        assert_eq!(plan.review_route, "standard-review");
        assert_eq!(plan.complexity, "standard");
        assert_eq!(plan.turns, FRONTEND_STANDARD_TURNS);
        assert_eq!(plan.token_budget, FRONTEND_STANDARD_TOKEN_BUDGET);
        assert!(plan
            .routing_reasons
            .contains(&"file_type:frontend".to_string()));
        assert!(plan
            .routing_reasons
            .contains(&"security_files:2".to_string()));
    }

    #[test]
    fn skip_has_zero_budget() {
        let plan = plan_budget(input("gate", "R1", 0, 0, 0)).expect("plan should succeed");

        assert!(!plan.should_review);
        assert_eq!(plan.review_route, "skip");
        assert_eq!(plan.token_budget, 0);
    }

    #[test]
    fn invalid_mode_errors() {
        let err = plan_budget(input("expensive", "R1", 10, 1, 0)).expect_err("mode should fail");

        assert!(err.to_string().contains("invalid budget mode"));
    }

    #[test]
    fn invalid_provider_errors() {
        let mut req = input("gate", "R1", 10, 1, 0);
        req.provider = "unknown-llm".to_string();
        let err = plan_budget(req).expect_err("provider should fail");
        assert!(err.to_string().contains("invalid provider"));
    }

    #[test]
    fn xai_provider_maps_grok_models_and_costs() {
        let mut trivial = input("gate", "R1", 50, 1, 0);
        trivial.provider = "xAI".to_string();
        let trivial_plan = plan_budget(trivial).expect("xai trivial plan should succeed");
        assert_eq!(trivial_plan.provider, "xai");
        assert_eq!(trivial_plan.model, "grok-4.3");
        assert_eq!(trivial_plan.estimated_cost_usd, "0.01");
        assert!(trivial_plan
            .routing_reasons
            .contains(&"provider:xai".to_string()));

        let mut fast = input("gate", "R2", 420, 3, 0);
        fast.provider = "xai".to_string();
        let fast_plan = plan_budget(fast).expect("xai fast plan should succeed");
        assert_eq!(fast_plan.model, "grok-4.3");
        assert_eq!(fast_plan.estimated_cost_usd, "0.08");

        let mut complex = input("gate", "R3", 3_500, 10, 1);
        complex.provider = "xai".to_string();
        let complex_plan = plan_budget(complex).expect("xai complex plan should succeed");
        assert_eq!(complex_plan.model, "grok-4.7");
        assert_eq!(complex_plan.estimated_cost_usd, "0.65");
    }

    #[test]
    fn openai_compatible_respects_model_override_and_skips_keep_none() {
        let mut req = input("gate", "R2", 420, 3, 0);
        req.provider = "openai-compatible".to_string();
        req.model_override = "llama-3.3-70b".to_string();
        let plan = plan_budget(req).expect("openai-compatible plan should succeed");
        assert_eq!(plan.provider, "openai-compatible");
        assert_eq!(plan.model, "llama-3.3-70b");
        assert!(plan
            .routing_reasons
            .contains(&"provider:openai-compatible".to_string()));

        let mut skip = input("gate", "R1", 0, 0, 0);
        skip.provider = "xai".to_string();
        skip.model_override = "grok-4.7".to_string();
        let skip_plan = plan_budget(skip).expect("skip plan should succeed");
        assert_eq!(skip_plan.model, "none");
    }

    #[test]
    fn security_files_stay_off_fast_trivial_and_large_frontend_lanes() {
        // The risk-routing floor (Slice 3 / item 7) relies on security_files>0 keeping a change
        // out of every cheap/auto-approve-eligible lane. Pin that contract here so a future budget
        // refactor cannot silently reopen a fast path for security-touching code.
        for (risk, diff, files) in [("R2", 60usize, 1usize), ("R2", 2_500, 3), ("R1", 50, 1)] {
            let plan =
                plan_budget(input("gate", risk, diff, files, files)).expect("plan should succeed");
            assert_ne!(
                plan.review_route, "trivial-review",
                "security_files>0 must not route to the trivial lane (risk={risk}, diff={diff})"
            );
            assert!(
                !plan
                    .routing_reasons
                    .contains(&"budget:fast_3k_standard".to_string()),
                "security_files>0 must not take the fast_3k_standard lane (risk={risk}, diff={diff})"
            );
        }

        // Non-vacuous large_frontend_fast guard: a large FRONTEND diff with security files must not
        // take the large_frontend_fast lane (which also requires security_files==0). The loop above
        // keeps has_frontend=false, so that lane is unreachable there; this case exercises it.
        let frontend_security = BudgetInput {
            mode: "gate".to_string(),
            risk_tier: "R2".to_string(),
            review_files: 20,
            skipped_files: 0,
            security_files: 2,
            diff_lines: 5_000,
            has_go: false,
            has_frontend: true,
            resolved_features: r#"{"security":"required","exhaustive_ledger":"on"}"#.to_string(),
            min_complexity: String::new(),
            provider: "anthropic".to_string(),
            model_override: String::new(),
        };
        let plan = plan_budget(frontend_security).expect("plan should succeed");
        assert!(
            !plan
                .routing_reasons
                .contains(&"budget:large_frontend_fast_standard".to_string()),
            "large frontend diff with security_files>0 must not take the large_frontend_fast lane"
        );
    }

    fn input(
        mode: &str,
        risk_tier: &str,
        diff_lines: usize,
        review_files: usize,
        security_files: usize,
    ) -> BudgetInput {
        BudgetInput {
            mode: mode.to_string(),
            risk_tier: risk_tier.to_string(),
            review_files,
            skipped_files: 0,
            security_files,
            diff_lines,
            has_go: true,
            has_frontend: false,
            resolved_features: r#"{"security":"required","exhaustive_ledger":"on"}"#.to_string(),
            min_complexity: String::new(),
            provider: "anthropic".to_string(),
            model_override: String::new(),
        }
    }
}
