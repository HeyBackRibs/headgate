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
    Classifier,
    Budget,
    Reconcile,
    EstablishedInput,
    Documentation,
}

impl FieldOwner {
    pub fn is_executed(self) -> bool {
        matches!(self, Self::Classifier | Self::Budget | Self::Reconcile)
    }
}

pub fn owner(fixture_id: &str, field: &str) -> Option<FieldOwner> {
    use FieldOwner::*;
    let (rt, rr, rp, doc) = match fixture_id {
        "r0-docs-auto-merge" | "r1-r2-mirror-approve" | "headgate-policy-r3-governance" => {
            (Classifier, Budget, Documentation, Documentation)
        }
        "headgate-self-edit-recovery" => (Classifier, Documentation, Documentation, Documentation),
        "r3-human-review-required" => (EstablishedInput, Budget, Documentation, Documentation),
        "malformed-reconciliation" => (EstablishedInput, Documentation, Reconcile, Documentation),
        "human-approval-override" | "feedback-triggered-rereview" | "stale-github-actions-cleanup" => {
            (EstablishedInput, Documentation, Documentation, Documentation)
        }
        "no-review-synchronize" => (Documentation, Documentation, Documentation, Documentation),
        _ => return None,
    };
    Some(match field {
        "risk_tier" => rt,
        "review_routing" => rr,
        "reconciliation_plan" => rp,
        "gate_state" | "mirror_action" | "cleanup_flag" | "auto_merge_eligible" => doc,
        _ => return None,
    })
}

pub fn documentation_reason(field: &str) -> (&'static str, &'static str) {
    match field {
        "risk_tier" => (".github/workflows/review.yml", "event/opt-in gating before classification"),
        "review_routing" => (".github/workflows/headgate.yml + review.yml", "event-path workflow routing"),
        "gate_state" => (".github/workflows/review.yml + human-gate.yml", "workflow gate orchestration status"),
        "mirror_action" => ("headgatectl cleanup-stale-reviews + review.yml", "mirror/dismiss via gh API"),
        "cleanup_flag" => ("headgatectl cleanup-stale-reviews", "stale actions review cleanup via gh"),
        "reconciliation_plan" => ("feedback.yml + headgatectl reconcile", "GraphQL thread resolution via gh"),
        "auto_merge_eligible" => ("workflow.rs auto-merge policy", "R0-only auto-merge policy"),
        _ => ("unknown", "unregistered"),
    }
}
