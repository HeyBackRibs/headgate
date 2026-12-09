const SEC_SEGMENTS: &str =
    "auth/|payment/|billing/|payout/|transfer/|transaction/|security/|middleware/auth|crypto/|secret";
const SEC_WORDS: &str = "token|jwt|oauth|oidc|saml|permission|rbac|acl|session|credential|password|passwd|login|signin|apikey|api_key|api-key|private_key|private-key|signing|hmac|x509|tls|mtls|cert|certificate|auth|authz|key|keyring|keystore|kms|vault";
const PAYMENT_TOKENS: &str = "payment/|billing/|payout/|transfer/|transaction/|funding|virtual_card|card_transfer|chargeback|refund|dispute|/bill_|/payment_|/billing_|/payout_|/transfer_|/transaction_|/ach_|_ach|settlement";

#[derive(Debug, Clone)]
pub struct ClassifyInput {
    pub changed_files: Vec<String>,
    pub diff_lines: usize,
    pub risk_override: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ClassifyOutput {
    pub risk_tier: String,
    pub security_count: usize,
    pub payment_count: usize,
    pub sec_filename_count: usize,
    pub governance_touched: bool,
}

pub fn is_security_path(path: &str, extra: &str) -> bool {
    if SEC_SEGMENTS.split('|').any(|s| path.contains(s)) {
        return true;
    }
    for (idx, _) in std::iter::once((0, ())).chain(path.match_indices('/').map(|(i, _)| (i + 1, ()))) {
        let tail = &path[idx..];
        if SEC_WORDS.split('|').any(|kw| {
            tail.strip_prefix(kw)
                .map(|r| r.strip_prefix('s').unwrap_or(r))
                .is_some_and(|r| r.is_empty() || matches!(r.as_bytes()[0], b'.' | b'_' | b'/' | b'-'))
        }) {
            return true;
        }
    }
    extra.split('|').map(str::trim).any(|p| !p.is_empty() && path.contains(p))
}

pub fn is_payment_path(path: &str) -> bool {
    PAYMENT_TOKENS.split('|').any(|t| path.contains(t))
}
pub fn is_governance_path(path: &str) -> bool {
    path.starts_with(".github/") || matches!(path, ".headgate.yml" | "CODEOWNERS" | "docs/CODEOWNERS" | "go.mod")
}
fn is_docs_or_config_file(path: &str) -> bool {
    [".md", ".txt", ".rst", ".lock", ".yml", ".yaml", ".toml", ".json"].iter().any(|e| path.ends_with(e))
        || path.starts_with("LICENSE")
        || path.starts_with("CHANGELOG")
        || path.starts_with(".github/workflows/")
        || matches!(
            path,
            "CODEOWNERS"
                | ".gitignore"
                | ".editorconfig"
                | "go.sum"
                | "go.mod"
                | "package-lock.json"
                | "yarn.lock"
                | "pnpm-lock.yaml"
                | "Gemfile.lock"
                | ".headgate.yml"
        )
}
pub fn valid_risk_override(label: Option<&str>) -> Option<String> {
    let s = label?.trim().strip_prefix("risk-override:")?;
    matches!(s, "R0" | "R1" | "R2" | "R3").then(|| s.into())
}
pub fn classify_risk(input: &ClassifyInput) -> Result<ClassifyOutput, String> {
    classify_with_extra_patterns(input, "")
}
pub fn classify_with_extra_patterns(
    input: &ClassifyInput,
    extra_security_patterns: &str,
) -> Result<ClassifyOutput, String> {
    let sec_fn = input.changed_files.iter().filter(|p| is_security_path(p, extra_security_patterns)).count();
    let payment_count = input.changed_files.iter().filter(|p| is_payment_path(p)).count();
    let security_count = if payment_count > 0 && sec_fn == 0 { payment_count } else { sec_fn };
    let governance_touched = input.changed_files.iter().any(|p| is_governance_path(p));
    let risk_tier = if governance_touched {
        "R3".into()
    } else if let Some(ov) = valid_risk_override(input.risk_override.as_deref()) {
        ov
    } else if input.changed_files.iter().all(|p| is_docs_or_config_file(p)) {
        "R0".into()
    } else if security_count > 0 {
        if input.diff_lines >= 1500 { "R3" } else { "R2" }.into()
    } else if input.diff_lines < 200 {
        "R1".into()
    } else if input.diff_lines >= 3000 {
        "R3".into()
    } else {
        "R2".into()
    };
    Ok(ClassifyOutput { risk_tier, security_count, payment_count, sec_filename_count: sec_fn, governance_touched })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn docs_governance_overrides_and_sec_patterns() {
        let tier = |files: &[&str], diff, ov: Option<&str>| {
            classify_risk(&ClassifyInput {
                changed_files: files.iter().map(|s| (*s).into()).collect(),
                diff_lines: diff,
                risk_override: ov.map(Into::into),
            })
            .unwrap()
            .risk_tier
        };
        assert_eq!(
            (
                tier(&["docs/guide.md"], 24, None).as_str(),
                tier(&[".github/workflows/headgate.yml"], 12, None).as_str(),
                tier(&["internal/util/strings.go"], 50, Some("risk-override:R3")).as_str(),
                tier(&[".github/workflows/ci.yml"], 40, Some("risk-override:R1")).as_str(),
                tier(&["internal/util/strings.go"], 50, Some("R1'; echo injected;")).as_str()
            ),
            ("R0", "R3", "R3", "R3", "R1")
        );
        for p in ["internal/session/token.go", "pkg/jwt/jwt.go", "oauth_handler.go", "crypto/keystore.go"] {
            assert!(is_security_path(p, ""));
        }
        for p in ["README.md", "frontend/TokenBadge.tsx", "pkg/tokenizer/tokenizer.go", "certification/report.go"] {
            assert!(!is_security_path(p, ""));
        }
    }
}
