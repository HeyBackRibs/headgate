use serde::{Deserialize, Serialize};
use serde_json::Value;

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
            ("budget_mode".into(), self.budget_mode.clone()),
            ("provider".into(), self.provider.clone()),
            ("should_review".into(), self.should_review.to_string()),
            ("review_route".into(), self.review_route.clone()),
            ("complexity".into(), self.complexity.clone()),
            ("model".into(), self.model.clone()),
            ("turns".into(), self.turns.to_string()),
            ("token_budget".into(), self.token_budget.to_string()),
            ("estimated_cost_usd".into(), self.estimated_cost_usd.clone()),
            ("latency_budget_seconds".into(), self.latency_budget_seconds.to_string()),
            ("review_timeout_minutes".into(), self.review_timeout_minutes.to_string()),
            ("ledger".into(), self.ledger.clone()),
            ("routing_reasons".into(), self.routing_reasons.join(",")),
        ]
    }
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }
}

pub fn plan_budget(input: BudgetInput) -> Result<BudgetPlan, String> {
    let mode = match input.mode.to_ascii_lowercase().as_str() {
        "gate" => "gate",
        "gate-replay" => "gate-replay",
        "audit" => "audit",
        _ => return Err(format!("invalid budget mode '{}'", input.mode)),
    };
    let provider = match input.provider.trim().to_ascii_lowercase().as_str() {
        "" | "anthropic" => "anthropic",
        "xai" => "xai",
        "openai-compatible" => "openai-compatible",
        _ => return Err(format!("invalid provider '{}'", input.provider)),
    };
    let ov = input.model_override.trim();
    let features: Value = if input.resolved_features.trim().is_empty() {
        Value::Object(Default::default())
    } else {
        serde_json::from_str(&input.resolved_features).map_err(|e| format!("invalid features: {e}"))?
    };
    let fval = |k: &str| features.get(k).and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();

    if input.review_files == 0 {
        return Ok(BudgetPlan {
            budget_mode: mode.into(),
            provider: provider.into(),
            should_review: false,
            review_route: "skip".into(),
            complexity: "skip".into(),
            model: "none".into(),
            turns: 0,
            token_budget: 0,
            estimated_cost_usd: "0.00".into(),
            latency_budget_seconds: 0,
            review_timeout_minutes: 0,
            ledger: "none".into(),
            routing_reasons: vec!["no_reviewable_files".into()],
        });
    }
    let risk = if matches!(input.risk_tier.as_str(), "R0" | "R1" | "R2" | "R3") {
        input.risk_tier.as_str()
    } else {
        "unclassified"
    };
    let mut reasons = vec![
        format!("risk:{risk}"),
        format!("diff_lines:{}", input.diff_lines),
        format!("review_files:{}", input.review_files),
        format!("security_files:{}", input.security_files),
        format!("provider:{provider}"),
    ];
    if input.has_go {
        reasons.push("file_type:go".into());
    }
    if input.has_frontend {
        reasons.push("file_type:frontend".into());
    }
    if fval("security") == "required" {
        reasons.push("policy:security_required".into());
    }
    if mode == "gate-replay" {
        reasons.push("mode:gate_replay".into());
        return Ok(mk(mode, provider, "gate-replay", "replay", "none", 0, 0, "0.00", 90, 2, "replay", reasons));
    }
    let deep = input.diff_lines > 3_000;
    let large_fe = mode == "gate"
        && input.security_files == 0
        && input.has_frontend
        && deep
        && input.diff_lines <= 12_000
        && input.review_files <= 100;
    let mut cx = match mode {
        "audit" => {
            reasons.push("mode:audit_full_ledger".into());
            if deep {
                "complex"
            } else {
                "standard"
            }
        }
        _ if large_fe => "standard",
        _ if deep => "complex",
        _ if risk == "R3" => "standard",
        _ if input.diff_lines < 200 && input.security_files == 0 && risk != "R2" => "trivial",
        _ => "standard",
    };
    let ledger = if mode == "audit" || fval("exhaustive_ledger") == "on" { "full" } else { "concise" };
    let expanded = mode == "audit" || input.diff_lines >= 750 || input.review_files >= 8;
    let fast_3k = mode == "gate" && input.security_files == 0 && input.has_go && !input.has_frontend && !deep;
    let mut fast_std = fast_3k || large_fe;
    if cx == "standard" && fast_3k && mode != "audit" {
        reasons.push("budget:fast_3k_standard".into());
    } else if cx == "standard" && large_fe {
        reasons.push("budget:large_frontend_fast_standard".into());
    } else if cx == "standard" && expanded && mode != "audit" && !input.has_frontend {
        reasons.push("budget:expanded_standard".into());
    }
    if input.min_complexity == "standard" && (cx == "trivial" || (cx == "standard" && fast_std)) {
        reasons.push("registry:prior_findings_deep".into());
        (cx, fast_std) = ("standard", false);
    }
    let (tier, route, cx_out, turns, tok, lat, to) = match cx {
        "trivial" => ("trivial", "trivial-review", "trivial", 8, 12_000, 110, 10),
        "standard" if fast_std => ("fast_standard", "fast-review", "fast-standard", 18, 48_000, 115, 10),
        "standard" if input.has_frontend => ("frontend_standard", "standard-review", "standard", 30, 80_000, 1_500, 28),
        "standard" if expanded => ("expanded_standard", "standard-review", "standard", 20, 45_000, 1_200, 20),
        "standard" => ("base_standard", "standard-review", "standard", 15, 32_000, 900, 15),
        _ => ("complex", "deep-review", "complex", 60, 120_000, 2_250, 60),
    };
    let (m, cost) = model_cost(provider, tier, ov);
    Ok(mk(mode, provider, route, cx_out, &m, turns, tok, cost, lat, to, ledger, reasons))
}

#[allow(clippy::too_many_arguments)]
fn mk(
    mode: &str,
    prov: &str,
    route: &str,
    cx: &str,
    model: &str,
    turns: u32,
    tok: u32,
    cost: &str,
    lat: u32,
    to: u32,
    ledger: &str,
    reasons: Vec<String>,
) -> BudgetPlan {
    BudgetPlan {
        budget_mode: mode.into(),
        provider: prov.into(),
        should_review: true,
        review_route: route.into(),
        complexity: cx.into(),
        model: model.into(),
        turns,
        token_budget: tok,
        estimated_cost_usd: cost.into(),
        latency_budget_seconds: lat,
        review_timeout_minutes: to,
        ledger: ledger.into(),
        routing_reasons: reasons,
    }
}

fn model_cost(provider: &str, tier: &str, ov: &str) -> (String, &'static str) {
    let (def, cost) = match (provider, tier) {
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
        (_, "frontend_standard") => ("claude-sonnet-4-6", "0.45"),
        (_, "expanded_standard") => ("claude-sonnet-4-6", "0.18"),
        (_, "base_standard") => ("claude-sonnet-4-6", "0.12"),
        _ => ("claude-opus-4-6", "1.50"),
    };
    (if ov.is_empty() { def } else { ov }.into(), cost)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_routes_providers_and_escalation_floor() {
        let mk_in = |diff, go, fe, prov: &str, min: &str, mode: &str| BudgetInput {
            mode: mode.into(),
            risk_tier: "R1".into(),
            review_files: 3,
            skipped_files: 0,
            security_files: 0,
            diff_lines: diff,
            has_go: go,
            has_frontend: fe,
            resolved_features: "{}".into(),
            min_complexity: min.into(),
            provider: prov.into(),
            model_override: String::new(),
        };
        assert_eq!(
            plan_budget(mk_in(100, true, false, "anthropic", "", "gate")).unwrap().review_route,
            "trivial-review"
        );
        let p = plan_budget(mk_in(400, true, false, "xai", "", "gate")).unwrap();
        assert_eq!((p.review_route.as_str(), p.model.as_str()), ("fast-review", "grok-4.3"));
        assert_eq!(
            plan_budget(mk_in(400, true, false, "xai", "standard", "gate")).unwrap().review_route,
            "standard-review"
        );
        assert_eq!(plan_budget(mk_in(5000, false, true, "anthropic", "", "gate")).unwrap().review_route, "fast-review");
        assert_eq!(plan_budget(mk_in(100, true, false, "anthropic", "", "gate-replay")).unwrap().complexity, "replay");
    }
}
