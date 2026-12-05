//! Per-(fixture, field) ownership registry for the end-to-end golden fixtures.
//!
//! The golden fixtures encode an END-TO-END orchestration contract (classify + budget + gate +
//! mirror + auto-merge + cleanup + feedback + human-gate). Only a subset of those fields is produced
//! by a `headgatectl` Rust producer that can be EXECUTED and asserted hermetically; the rest are
//! owned by YAML workflows / JS scripts / established inputs. This registry records the owner of
//! every field of every fixture so the parity command can (a) hard-fail if a field has no owner and
//! (b) emit an honest documentation manifest, and so the test suite can DRIVE its executed
//! assertions from the same table — no field is silently shadow-modeled or skipped.

use serde::Serialize;

pub const FIELDS: &[&str] = &[
    "risk_tier",
    "review_routing",
    "gate_state",
    "mirror_action",
    "cleanup_flag",
    "reconciliation_plan",
    "auto_merge_eligible",
];

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldOwner {
    /// Executed: the live classifier (PREPARE_SCRIPT) via classify_harness.
    Classifier,
    /// Executed: budget.rs::plan_budget review lane.
    Budget,
    /// Executed: reconcile.rs reconciliation-contract validation.
    Reconcile,
    /// A fixture-declared input consumed by a downstream executed producer (e.g. an established
    /// risk label fed to the gate), or a trivially-constant passthrough; not itself derived.
    EstablishedInput,
    /// No hermetically-executable Rust/JS producer: owned by a YAML workflow / JS script / policy.
    /// Recorded in the documentation manifest; MUST NOT be asserted as executed.
    Documentation,
}

impl FieldOwner {
    pub fn is_executed(self) -> bool {
        matches!(self, Self::Classifier | Self::Budget | Self::Reconcile)
    }
}

/// Owner of a (fixture_id, field). `None` => the fixture is unknown to the registry; the caller
/// MUST hard-fail (no silent default), so a new fixture cannot ship without a registered owner.
pub fn owner(fixture_id: &str, field: &str) -> Option<FieldOwner> {
    use FieldOwner::*;
    let risk_tier = match fixture_id {
        // Fresh-dispatch + governance-force => the live classifier produces the tier.
        "r0-docs-auto-merge"
        | "r1-r2-mirror-approve"
        | "headgate-policy-r3-governance"
        | "headgate-self-edit-recovery" => Classifier,
        // Tier is an established (human-pinned / prior / housekeeping) input, not classifier-derived.
        "r3-human-review-required"
        | "malformed-reconciliation"
        | "human-approval-override"
        | "feedback-triggered-rereview"
        | "stale-github-actions-cleanup" => EstablishedInput,
        // synchronize DOES classify in production; the fixture's `unclassified` reflects an opt-in /
        // event-gating outcome owned by review.yml, not the engine.
        "no-review-synchronize" => Documentation,
        _ => return None,
    };
    let review_routing = match fixture_id {
        // Fresh-dispatch lane => plan_budget owns it.
        "r0-docs-auto-merge"
        | "r1-r2-mirror-approve"
        | "r3-human-review-required"
        | "headgate-policy-r3-governance" => Budget,
        // Event-path routing labels (human-gate / feedback-rereview / self-edit / cleanup /
        // reconciliation-contract-check / none) are workflow-dispatch owned.
        "malformed-reconciliation"
        | "human-approval-override"
        | "no-review-synchronize"
        | "feedback-triggered-rereview"
        | "headgate-self-edit-recovery"
        | "stale-github-actions-cleanup" => Documentation,
        _ => return None,
    };
    let reconciliation_plan = match fixture_id {
        // Executed: the malformed reconciliation contract is validated by reconcile.rs.
        "malformed-reconciliation" => Reconcile,
        "r0-docs-auto-merge"
        | "r1-r2-mirror-approve"
        | "r3-human-review-required"
        | "headgate-policy-r3-governance"
        | "human-approval-override"
        | "no-review-synchronize"
        | "feedback-triggered-rereview"
        | "headgate-self-edit-recovery"
        | "stale-github-actions-cleanup" => Documentation,
        _ => return None,
    };
    // The end-to-end gate/mirror/cleanup/auto-merge SEMANTIC values are the orchestration contract
    // (workflow gate job + auto-merge policy + cleanup script). evaluate_gate's NATIVE behavior is
    // asserted directly in the gate tests; here these fields are Documentation to avoid masking the
    // producer behind a lossy vocabulary mapping.
    let orchestration = match fixture_id {
        "r0-docs-auto-merge"
        | "r1-r2-mirror-approve"
        | "r3-human-review-required"
        | "headgate-policy-r3-governance"
        | "malformed-reconciliation"
        | "human-approval-override"
        | "no-review-synchronize"
        | "feedback-triggered-rereview"
        | "headgate-self-edit-recovery"
        | "stale-github-actions-cleanup" => Documentation,
        _ => return None,
    };
    Some(match field {
        "risk_tier" => risk_tier,
        "review_routing" => review_routing,
        "reconciliation_plan" => reconciliation_plan,
        "gate_state" | "mirror_action" | "cleanup_flag" | "auto_merge_eligible" => orchestration,
        _ => return None,
    })
}

/// Owner-file + reason attribution for a Documentation-owned field (keyed by field).
pub fn documentation_reason(field: &str) -> (&'static str, &'static str) {
    match field {
        "risk_tier" => (
            ".github/workflows/review.yml (opt-in / event gating)",
            "synchronize and other events that do not reach classification leave the tier unclassified; owned by the workflow opt-in/event gate, not the engine",
        ),
        "review_routing" => (
            ".github/workflows/headgate.yml + review.yml (event dispatch)",
            "event-path routing labels (human-gate, feedback-rereview, self-edit-recovery, cleanup, reconciliation-contract-check, none) are decided by the workflow dispatch, not a single Rust producer",
        ),
        "gate_state" => (
            ".github/workflows/review.yml gate job + human-gate flow",
            "the end-to-end gate status is set by the workflow gate job; evaluate_gate's native decision is asserted directly in the gate tests",
        ),
        "mirror_action" => (
            ".github/headgate/scripts/cleanup-stale-actions-reviews.js + review.yml mirror step",
            "the mirror/dismiss action is performed by the workflow mirror step and the cleanup script (which needs gh); not hermetically executable here",
        ),
        "cleanup_flag" => (
            ".github/headgate/scripts/cleanup-stale-actions-reviews.js",
            "stale-actions cleanup is a JS+gh action distinct from evaluate_gate.cleanup_stale_actions_reviews; not hermetically executable here",
        ),
        "reconciliation_plan" => (
            "feedback workflow + reconcile orchestration",
            "non-malformed reconciliation plans depend on GraphQL thread state fetched via gh; not hermetically executable here",
        ),
        "auto_merge_eligible" => (
            "auto-merge workflow (R0-only policy)",
            "the R0-only auto-merge policy lives in the auto-merge workflow, distinct from evaluate_gate.auto_merge_eligible (which only reflects no-blockers)",
        ),
        _ => (
            "unknown",
            "no documentation attribution registered for this field",
        ),
    }
}
