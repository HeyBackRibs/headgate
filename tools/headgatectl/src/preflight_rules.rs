use serde::Serialize;
use std::path::Path;

const PARAMETER_LIMIT: usize = 5;

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct RuleFinding {
    pub rule_id: &'static str,
    pub title: &'static str,
    pub severity: &'static str,
    pub confidence: &'static str,
    pub path: String,
    pub line: usize,
    pub message: String,
    pub remediation: &'static str,
}

/// The single source of truth for "did the rule engine evaluate this file?".
/// Combines the two early-return gates of analyze_file: production file AND `.go`.
pub fn is_analyzable_source(path: &Path, contents: &str) -> bool {
    let path_lower = path.to_string_lossy().to_ascii_lowercase();
    !is_non_production_support_file(&path_lower, contents) && path_lower.ends_with(".go")
}

pub fn analyze_file(path: &Path, contents: &str) -> Vec<RuleFinding> {
    if !is_analyzable_source(path, contents) {
        return Vec::new();
    }
    let path_text = path.to_string_lossy().to_string();
    let path_lower = path_text.to_ascii_lowercase();

    let lines: Vec<&str> = contents.lines().collect();
    let mut findings = Vec::new();

    findings.extend(find_hardcoded_secrets(&path_text, &lines));
    findings.extend(find_sql_injection_patterns(&path_text, &lines));
    findings.extend(find_insecure_http(&path_text, &path_lower, &lines));
    findings.extend(find_cors_credentials(&path_text, &lines));
    findings.extend(find_open_redirect_or_xss(&path_text, &lines));
    findings.extend(find_global_mutation_risks(&path_text, &lines));
    findings.extend(find_resource_cleanup_and_ignored_errors(&path_text, &lines));
    findings.extend(find_retry_control_flow_risks(&path_text, &lines));
    findings.extend(find_permissive_open_file(&path_text, &path_lower, &lines));
    findings.extend(find_http_client_without_timeout(&path_text, &lines));
    findings.extend(find_request_without_context(&path_text, &lines));
    findings.extend(find_deprecated_ioutil(&path_text, &lines));
    findings.extend(find_missing_context(&path_text, &path_lower, &lines));
    findings.extend(find_large_parameter_lists(&path_text, &lines));
    findings.extend(find_sensitive_map_interface(
        &path_text,
        &path_lower,
        &lines,
    ));

    findings
}

fn find_hardcoded_secrets(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            let lower = line.to_ascii_lowercase();
            contains_secret_name(&lower)
                && quoted_literal_min_len(line, 8)
                && looks_like_secret_assignment(&lower)
                && !is_secret_rule_negative_control(line, &lower)
        })
        .map(|(index, _)| {
            finding(
                "SEC-SECRET-001",
                "Hardcoded secret-like value",
                "critical",
                "medium",
                (path, index + 1),
                "Code contains a hardcoded credential or secret-like value.",
                "Load secrets from the approved secret manager or environment wiring and avoid logging them.",
            )
        })
        .collect()
}

fn looks_like_secret_assignment(lower: &str) -> bool {
    lower.contains('=')
        || lower.contains(":=")
        || lower.contains("setenv(")
        || lower.contains("set(")
}

fn is_secret_rule_negative_control(line: &str, lower: &str) -> bool {
    lower.contains("token_budget")
        || lower.contains("token budget")
        || lower.contains("\"max_tokens\"")
        || lower.contains("sec_pattern")
        || lower.contains("secret pattern")
        || lower.contains("secret-like")
        || lower.contains("secret manager")
        || lower.contains("github_token")
        || lower.contains("gh_token")
        || lower.contains("token may lack")
        || lower.contains("${{ secrets.")
        || header_set_uses_non_literal_secret_value(line, lower)
}

fn header_set_uses_non_literal_secret_value(line: &str, lower: &str) -> bool {
    let is_secret_header_name = lower.contains(".set(\"x-api-key\"")
        || lower.contains(".set(\"authorization\"")
        || lower.contains(".set(\"proxy-authorization\"");
    if !is_secret_header_name {
        return false;
    }

    line.split_once(',').is_some_and(|(_, value)| {
        let value = value.trim_start();
        !value.starts_with('"') && !value.starts_with('`') && !value.starts_with('\'')
    })
}

fn find_sql_injection_patterns(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            let upper = line.to_ascii_uppercase();
            let has_sql = ["SELECT ", "INSERT ", "UPDATE ", "DELETE ", "ORDER BY"]
                .iter()
                .any(|keyword| upper.contains(keyword));
            has_sql && (line.contains("fmt.Sprintf") || line.contains(" + ") || line.contains("${"))
        })
        .map(|(index, _)| {
            finding(
                "SEC-SQL-001",
                "Dynamic SQL construction",
                "critical",
                "high",
                (path, index + 1),
                "SQL is constructed dynamically from string interpolation or concatenation.",
                "Use parameterized queries and allowlist dynamic identifiers such as ORDER BY columns.",
            )
        })
        .collect()
}

fn find_insecure_http(path: &str, path_lower: &str, lines: &[&str]) -> Vec<RuleFinding> {
    if !is_sensitive_path(path_lower) {
        return Vec::new();
    }

    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("http://"))
        .map(|(index, _)| {
            finding(
                "GOSEC-HTTP-001",
                "Plaintext internal or payment HTTP endpoint",
                "high",
                "high",
                (path, index + 1),
                "Sensitive service path uses plaintext HTTP.",
                "Use HTTPS or an internal transport with authenticated encryption.",
            )
        })
        .collect()
}

fn find_cors_credentials(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    let wildcard = lines
        .iter()
        .enumerate()
        .find(|(_, line)| line.contains("Access-Control-Allow-Origin") && line.contains('*'));
    let credentials = lines.iter().any(|line| {
        line.contains("Access-Control-Allow-Credentials")
            && (line.contains("true") || line.contains("True"))
    });

    match (wildcard, credentials) {
        (Some((index, _)), true) => vec![finding(
            "GOSEC-CORS-001",
            "Wildcard CORS origin with credentials",
            "critical",
            "high",
            (path, index + 1),
            "CORS allows any origin while credentials are enabled.",
            "Return an allowlisted origin when credentials are enabled.",
        )],
        _ => Vec::new(),
    }
}

fn find_open_redirect_or_xss(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    let mut findings = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.contains("http.Redirect")
            && (line.contains("URL.Query()")
                || line.contains("FormValue(")
                || line.contains("Query().Get("))
        {
            findings.push(finding(
                "SEC-REDIRECT-001",
                "Redirect target controlled by request input",
                "critical",
                "medium",
                (path, index + 1),
                "Redirect target appears to come directly from request input.",
                "Allowlist redirect destinations or resolve them to internal routes.",
            ));
        }

        if (line.contains("fmt.Fprintf") || line.contains("Write("))
            && (line.contains("URL.Query()") || line.contains("Query().Get("))
        {
            findings.push(finding(
                "SEC-XSS-001",
                "Request input reflected into response",
                "critical",
                "medium",
                (path, index + 1),
                "Request input appears to be reflected into an HTTP response.",
                "Escape output or render through a safe template context.",
            ));
        }
    }
    findings
}

fn find_global_mutation_risks(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    let mut findings = Vec::new();
    let mut package_scope = true;
    let mut in_var_block = false;
    let mut mutable_globals = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("func ") {
            package_scope = false;
        }

        if package_scope {
            if in_var_block {
                if trimmed.starts_with(')') {
                    in_var_block = false;
                    continue;
                }
                if let Some(global) = mutable_global_from_declaration(trimmed, index + 1) {
                    mutable_globals.push(global);
                }
                continue;
            }

            if trimmed.starts_with("var ") {
                let declaration = trimmed.trim_start_matches("var ").trim_start();
                if declaration.starts_with('(') {
                    in_var_block = true;
                    continue;
                }
                if let Some(global) = mutable_global_from_declaration(declaration, index + 1) {
                    mutable_globals.push(global);
                }
            }
        }

        if !package_scope {
            for global in &mut mutable_globals {
                if !is_global_write(trimmed, &global.name) {
                    continue;
                }
                global.write_seen = true;
                findings.push(finding(
                    "GO-RACE-001",
                    "Unsynchronized global mutation",
                    "high",
                    "medium",
                    (path, index + 1),
                    "Mutable package-level state appears to be changed from executable code.",
                    "Avoid globals or protect shared state with synchronization.",
                ));
            }
        }
    }

    for global in mutable_globals {
        if global.risky_without_write || global.write_seen {
            findings.push(finding(
                "GO-GLOBAL-001",
                "Mutable package-level state",
                "high",
                "medium",
                (path, global.line),
                "Package-level mutable state can race across requests or retain sensitive data.",
                "Inject dependencies through constructors and guard shared mutable state with synchronization.",
            ));
        }
    }

    findings
}

fn mutable_global_from_declaration(declaration: &str, line: usize) -> Option<MutableGlobal> {
    let code = declaration.split("//").next()?.trim();
    if code.is_empty() {
        return None;
    }

    let lower = code.to_ascii_lowercase();
    if is_prometheus_collector_declaration(&lower) {
        return None;
    }

    let has_mutable_shape = lower.contains("map[")
        || lower.contains("*sql.db")
        || lower.contains("counter")
        || contains_secret_name(&lower);
    if !has_mutable_shape {
        return None;
    }

    let name = code
        .split(|ch: char| ch.is_whitespace() || ch == '=')
        .next()
        .unwrap_or("")
        .trim();
    if name.is_empty() || !is_valid_go_identifier(name) {
        return None;
    }

    let name_lower = name.to_ascii_lowercase();
    Some(MutableGlobal {
        name: name.to_string(),
        line,
        risky_without_write: lower.contains("*sql.db")
            || name_lower.contains("cache")
            || name_lower.contains("counter")
            || contains_secret_name(&lower)
            || contains_secret_name(&name_lower),
        write_seen: false,
    })
}

fn is_global_write(line: &str, global: &str) -> bool {
    let code = line.split("//").next().unwrap_or("").trim();
    if code.is_empty() {
        return false;
    }

    if contains_identifier_followed_by(code, global, "++")
        || contains_identifier_followed_by(code, global, "--")
        || starts_with_call_argument(code, "delete", global)
        || starts_with_call_argument(code, "clear", global)
    {
        return true;
    }

    let Some(eq_index) = assignment_operator_index(code) else {
        return false;
    };
    let lhs = code[..eq_index]
        .trim()
        .trim_end_matches(['+', '-', '*', '/', '%', '&', '|', '^'])
        .trim();

    lhs.split(',')
        .any(|part| lhs_part_writes_global(part, global))
}

fn lhs_part_writes_global(part: &str, global: &str) -> bool {
    let part = part.trim().trim_start_matches('*').trim();
    if part == global {
        return true;
    }

    part.strip_prefix(global)
        .is_some_and(|rest| rest.trim_start().starts_with('['))
}

fn starts_with_call_argument(line: &str, function: &str, global: &str) -> bool {
    let Some(arguments) = line
        .strip_prefix(function)
        .and_then(|rest| rest.strip_prefix('('))
    else {
        return false;
    };
    arguments.trim_start().starts_with(global)
}

fn assignment_operator_index(line: &str) -> Option<usize> {
    for (index, ch) in line.char_indices() {
        if ch != '=' {
            continue;
        }

        let previous = line[..index].chars().next_back();
        let next = line[index + 1..].chars().next();
        if matches!(previous, Some(':' | '=' | '!' | '<' | '>')) || matches!(next, Some('=' | '>'))
        {
            continue;
        }

        return Some(index);
    }

    None
}

fn contains_identifier_followed_by(line: &str, identifier: &str, suffix: &str) -> bool {
    for (index, _) in line.match_indices(identifier) {
        let previous = line[..index].chars().next_back();
        if previous.is_some_and(is_identifier_char) || previous == Some('.') {
            continue;
        }

        let after = &line[index + identifier.len()..];
        if after.starts_with(suffix) {
            return true;
        }
    }

    false
}

fn is_identifier_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

fn is_valid_go_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first.is_ascii_alphabetic()) && chars.all(is_identifier_char)
}

#[derive(Debug)]
struct MutableGlobal {
    name: String,
    line: usize,
    risky_without_write: bool,
    write_seen: bool,
}

fn find_resource_cleanup_and_ignored_errors(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    let mut findings = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if is_ignored_error_line(line) && !is_framework_ignored_error(lines, index, line) {
            findings.push(finding(
                "GO-ERR-001",
                "Ignored error result",
                "high",
                "high",
                (path, index + 1),
                "An error result is ignored in executable code.",
                "Check the error and return or log with a concrete reason.",
            ));
        }

        if (line.contains(".Do(") || line.contains("http.Get("))
            && !nearby_contains(lines, index, "Body.Close")
        {
            findings.push(finding(
                "GO-RESOURCE-001",
                "HTTP response body may not be closed",
                "high",
                "medium",
                (path, index + 1),
                "HTTP response is created without a nearby Body.Close call.",
                "Close response bodies with `defer resp.Body.Close()` after nil/error checks.",
            ));
        }

        if line.contains("os.OpenFile") && !nearby_contains(lines, index, ".Close()") {
            findings.push(finding(
                "GO-RESOURCE-002",
                "Opened file may not be closed",
                "high",
                "medium",
                (path, index + 1),
                "File handle is opened without a nearby Close call.",
                "Close opened files with `defer file.Close()` after checking the open error.",
            ));
        }

        if line.contains("panic(") {
            findings.push(finding(
                "GO-PANIC-001",
                "Panic in production path",
                "high",
                "medium",
                (path, index + 1),
                "Production code appears to panic instead of returning an error.",
                "Return an error with context so callers can handle the failure.",
            ));
        }
    }
    findings
}

fn is_ignored_error_line(line: &str) -> bool {
    line.contains("_, _ :=")
        || line.contains(", _ :=")
        || line.contains(", _ =")
        || line.contains("_ = json.")
        || line.contains("_ = ioutil.")
        || line.contains("_ = io.")
}

fn is_framework_ignored_error(lines: &[&str], index: usize, line: &str) -> bool {
    if !line.contains("io.WriteString") {
        return false;
    }

    enclosing_function_signature(lines, index)
        .and_then(|signature| function_name(&signature.text))
        .is_some_and(|name| name == "MarshalGQL")
}

fn enclosing_function_signature(lines: &[&str], target_index: usize) -> Option<FunctionSignature> {
    function_signatures(lines).into_iter().find(|signature| {
        let start = signature.line - 1;
        if start > target_index {
            return false;
        }
        let body_line_count = collect_function_body(lines, start).lines().count();
        target_index < start + body_line_count
    })
}

fn find_retry_control_flow_risks(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    let mut findings = Vec::new();
    for signature in function_signatures(lines) {
        let Some(name) = function_name(&signature.text) else {
            continue;
        };
        let receiver = function_receiver_name(&signature.text);
        let body = collect_function_body(lines, signature.line - 1);
        if body
            .lines()
            .skip(1)
            .any(|line| has_recursive_call(line, &name, receiver.as_deref()))
        {
            findings.push(finding(
                "GO-RETRY-001",
                "Recursive retry/control flow",
                "high",
                "medium",
                (path, signature.line),
                "Function appears to call itself, which is risky for retry control flow.",
                "Use bounded loops with explicit retry limits and context cancellation.",
            ));
        }
    }

    for (index, line) in lines.iter().enumerate() {
        if line.contains("go func") && nearby_contains(lines, index, "for {") {
            findings.push(finding(
                "GO-GOROUTINE-001",
                "Unbounded goroutine loop",
                "critical",
                "medium",
                (path, index + 1),
                "A goroutine appears to run an unbounded loop.",
                "Use context cancellation, bounded retries, and clear exit conditions.",
            ));
        }
    }

    findings
}

fn has_recursive_call(line: &str, name: &str, receiver: Option<&str>) -> bool {
    let code = line.split("//").next().unwrap_or("");
    if receiver.is_none() && contains_bare_call(code, name) {
        return true;
    }

    receiver
        .filter(|receiver| !receiver.is_empty() && *receiver != "_")
        .is_some_and(|receiver| code.contains(&format!("{receiver}.{name}(")))
}

fn contains_bare_call(line: &str, name: &str) -> bool {
    for (index, _) in line.match_indices(name) {
        let previous = line[..index].chars().next_back();
        if previous.is_some_and(is_identifier_char) || previous == Some('.') {
            continue;
        }

        let after = &line[index + name.len()..];
        if after.starts_with('(') {
            return true;
        }
    }

    false
}

fn function_receiver_name(signature: &str) -> Option<String> {
    let after_func = signature.strip_prefix("func ")?;
    if !after_func.starts_with('(') {
        return None;
    }

    let receiver_end = after_func.find(')')?;
    after_func[1..receiver_end]
        .split_whitespace()
        .next()
        .map(str::to_string)
}

fn find_permissive_open_file(path: &str, path_lower: &str, lines: &[&str]) -> Vec<RuleFinding> {
    if !is_sensitive_path(path_lower) {
        return Vec::new();
    }

    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            line.contains("os.OpenFile")
                && (line.contains("0666")
                    || line.contains("0777")
                    || line.contains("0o666")
                    || line.contains("0o777")
                    || line.contains("fs.ModePerm"))
        })
        .map(|(index, _)| {
            finding(
                "GOSEC-FILE-001",
                "Permissive sensitive file mode",
                "high",
                "medium",
                (path, index + 1),
                "Sensitive file is opened with group/world permissions.",
                "Use the narrowest owner-only permission such as 0600 for sensitive logs or data.",
            )
        })
        .collect()
}

fn find_http_client_without_timeout(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    let mut findings = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if !line.contains("http.Client{") {
            continue;
        }

        let block = collect_block(lines, index);
        if !block.contains("Timeout:") {
            findings.push(finding(
                "GO-HTTP-001",
                "HTTP client without timeout",
                "high",
                "high",
                (path, index + 1),
                "HTTP client has no timeout and can hang indefinitely.",
                "Set a non-zero Timeout or use a client factory that enforces deadlines.",
            ));
        }
    }
    findings
}

fn find_request_without_context(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("http.NewRequest("))
        .map(|(index, _)| {
            finding(
                "GO-HTTP-002",
                "HTTP request without context",
                "high",
                "high",
                (path, index + 1),
                "HTTP request is created without caller context.",
                "Use `http.NewRequestWithContext` so cancellation and deadlines propagate.",
            )
        })
        .collect()
}

fn find_deprecated_ioutil(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("ioutil."))
        .map(|(index, _)| {
            finding(
                "GO-DEPRECATED-001",
                "Deprecated ioutil usage",
                "medium",
                "high",
                (path, index + 1),
                "Code uses deprecated ioutil APIs.",
                "Use the corresponding `io` or `os` package replacement.",
            )
        })
        .collect()
}

fn find_missing_context(path: &str, path_lower: &str, lines: &[&str]) -> Vec<RuleFinding> {
    if !requires_context(path_lower) {
        return Vec::new();
    }

    function_signatures(lines)
        .into_iter()
        .filter(|signature| {
            signature.exported
                && !signature.text.contains("context.Context")
                && !is_constructor_signature(&signature.text)
        })
        .map(|signature| finding(
            "GO-CTX-001",
            "Exported handler or service method lacks context",
            "medium",
            "medium",
            (path, signature.line),
            "Exported handler/service function does not accept context.Context.",
            "Accept context.Context as the first parameter where repository patterns require cancellation and deadlines.",
        ))
        .collect()
}

fn find_large_parameter_lists(path: &str, lines: &[&str]) -> Vec<RuleFinding> {
    function_signatures(lines)
        .into_iter()
        .filter(|signature| count_parameters(&signature.text) > PARAMETER_LIMIT)
        .map(|signature| finding(
            "GO-FUNC-001",
            "Function parameter count exceeds threshold",
            "medium",
            "medium",
            (path, signature.line),
            format!(
                "Function has more than {PARAMETER_LIMIT} parameters, which makes call sites error-prone."
            ),
            "Group related parameters into an input struct.",
        ))
        .collect()
}

fn find_sensitive_map_interface(path: &str, path_lower: &str, lines: &[&str]) -> Vec<RuleFinding> {
    if !is_sensitive_path(path_lower) {
        return Vec::new();
    }

    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            line.contains("map[string]interface{}") || line.contains("map[string]any")
        })
        .map(|(index, _)| {
            finding(
                "GO-TYPED-001",
                "Untyped map in sensitive path",
                "medium",
                "high",
                (path, index + 1),
                "Sensitive payment/audit/cache code uses an untyped string map.",
                "Use a typed struct so required fields and redaction behavior are explicit.",
            )
        })
        .collect()
}

fn function_signatures(lines: &[&str]) -> Vec<FunctionSignature> {
    let mut signatures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("func ") {
            continue;
        }

        let text = collect_signature(lines, index);
        signatures.push(FunctionSignature {
            line: index + 1,
            exported: exported_function_name(&text),
            text,
        });
    }
    signatures
}

fn function_name(signature: &str) -> Option<String> {
    let after_func = signature.strip_prefix("func ")?;
    let name = if after_func.starts_with('(') {
        let receiver_end = after_func.find(')')?;
        after_func[receiver_end + 1..].trim_start()
    } else {
        after_func
    };
    let name = name.split('(').next()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn is_constructor_signature(signature: &str) -> bool {
    function_name(signature).is_some_and(|name| name.starts_with("New"))
}

fn collect_signature(lines: &[&str], start: usize) -> String {
    let mut text = String::new();
    for line in lines.iter().skip(start) {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(line.trim());
        if line.contains('{') {
            break;
        }
    }
    text
}

fn collect_function_body(lines: &[&str], start: usize) -> String {
    let mut text = String::new();
    let mut depth = 0i32;
    let mut entered = false;
    for line in lines.iter().skip(start).take(80) {
        text.push_str(line);
        text.push('\n');
        depth += line.matches('{').count() as i32;
        if line.contains('{') {
            entered = true;
        }
        depth -= line.matches('}').count() as i32;
        if entered && depth <= 0 {
            break;
        }
    }
    text
}

fn collect_block(lines: &[&str], start: usize) -> String {
    let mut text = String::new();
    let mut depth = 0i32;
    for line in lines.iter().skip(start).take(12) {
        text.push_str(line);
        text.push('\n');
        depth += line.matches('{').count() as i32;
        depth -= line.matches('}').count() as i32;
        if depth <= 0 && line.contains('}') {
            break;
        }
    }
    text
}

fn nearby_contains(lines: &[&str], start: usize, needle: &str) -> bool {
    lines
        .iter()
        .skip(start)
        .take(12)
        .any(|line| line.contains(needle))
}

fn exported_function_name(signature: &str) -> bool {
    let Some(after_func) = signature.strip_prefix("func ") else {
        return false;
    };
    let name = if after_func.starts_with('(') {
        let Some(receiver_end) = after_func.find(')') else {
            return false;
        };
        after_func[receiver_end + 1..].trim_start()
    } else {
        after_func
    };

    name.chars().next().is_some_and(char::is_uppercase)
}

fn count_parameters(signature: &str) -> usize {
    let Some(start) = function_parameter_start(signature) else {
        return 0;
    };
    let Some(end) = signature[start + 1..].find(')') else {
        return 0;
    };
    let params = &signature[start + 1..start + 1 + end];
    let trimmed = params.trim();
    if trimmed.is_empty() {
        0
    } else {
        trimmed.split(',').count()
    }
}

fn function_parameter_start(signature: &str) -> Option<usize> {
    let after_func = signature.strip_prefix("func ")?;
    if after_func.starts_with('(') {
        let receiver_end = after_func.find(')')?;
        let offset = "func ".len() + receiver_end + 1;
        signature[offset..].find('(').map(|start| offset + start)
    } else {
        signature.find('(')
    }
}

fn requires_context(path_lower: &str) -> bool {
    path_lower.contains("transport-inbound")
        || path_lower.contains("internal/commands")
        || path_lower.contains("internal/queries")
        || path_lower.contains("transport-outbound/grpc")
        || path_lower.contains("internal/api")
        || path_lower.contains("server")
}

fn is_sensitive_path(path_lower: &str) -> bool {
    [
        "payment",
        "payments",
        "billing",
        "payout",
        "transfer",
        "transaction",
        "auth",
        "security",
        "audit",
        "cache",
        "secret",
    ]
    .iter()
    .any(|needle| path_lower.contains(needle))
}

fn contains_secret_name(lower: &str) -> bool {
    [
        "password",
        "secret",
        "api_key",
        "apikey",
        "token",
        "private_key",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn is_test_or_fixture_path(path_lower: &str) -> bool {
    path_lower.contains("/tests/")
        || path_lower.contains("/testdata/")
        || path_lower.ends_with("_test.go")
        || path_lower.ends_with(".test.js")
        || path_lower.ends_with(".test.ts")
        || path_lower.ends_with(".test.tsx")
}

fn is_non_production_support_file(path_lower: &str, contents: &str) -> bool {
    is_test_or_fixture_path(path_lower)
        || is_mock_support_path(path_lower)
        || is_generated_support_path(path_lower)
        || has_generated_file_marker(contents)
}

fn is_mock_support_path(path_lower: &str) -> bool {
    path_lower.contains("/mocks/")
        || path_lower.contains("/mock/")
        || path_lower.ends_with("_mock.go")
        || path_lower.ends_with("_mocks.go")
        || path_lower
            .rsplit('/')
            .next()
            .is_some_and(|filename| filename.starts_with("mock_"))
}

fn is_generated_support_path(path_lower: &str) -> bool {
    path_lower.starts_with("internal/generated/")
        || path_lower.contains("/internal/generated/")
        || path_lower.ends_with("_generated.go")
        || path_lower.ends_with(".generated.go")
}

fn has_generated_file_marker(contents: &str) -> bool {
    contents.lines().take(5).any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.contains("code generated") && lower.contains("do not edit")
    })
}

fn is_prometheus_collector_declaration(lower: &str) -> bool {
    [
        "promauto.newcounter",
        "promauto.newgauge",
        "promauto.newhistogram",
        "promauto.newsummary",
        "prometheus.newcounter",
        "prometheus.newgauge",
        "prometheus.newhistogram",
        "prometheus.newsummary",
    ]
    .iter()
    .any(|constructor| lower.contains(constructor))
}

fn quoted_literal_min_len(line: &str, min_len: usize) -> bool {
    for quote in ['"', '`', '\''] {
        let mut parts = line.split(quote);
        while parts.next().is_some() {
            let Some(value) = parts.next() else {
                break;
            };
            if value.len() >= min_len {
                return true;
            }
        }
    }
    false
}

fn finding(
    rule_id: &'static str,
    title: &'static str,
    severity: &'static str,
    confidence: &'static str,
    location: (&str, usize),
    message: impl Into<String>,
    remediation: &'static str,
) -> RuleFinding {
    RuleFinding {
        rule_id,
        title,
        severity,
        confidence,
        path: location.0.to_string(),
        line: location.1,
        message: message.into(),
        remediation,
    }
}

struct FunctionSignature {
    line: usize,
    exported: bool,
    text: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn detects_custom_go_security_rules() {
        let source = r#"package payment
import "net/http"
const endpoint = "http://payments.internal"
var apiKey = "super-secret-value"
func configure(w http.ResponseWriter) {
  w.Header().Set("Access-Control-Allow-Origin", "*")
  w.Header().Set("Access-Control-Allow-Credentials", "true")
  _, _ = os.OpenFile("audit.log", os.O_CREATE, 0666)
  _ = http.Client{}
  var metadata map[string]interface{}
  _ = metadata
}
func ProcessPayment(a string, b string, c string, d string, e string, f string) {}
"#;

        let findings = analyze_file(&PathBuf::from("internal/payment/client.go"), source);
        let rule_ids: Vec<&str> = findings.iter().map(|finding| finding.rule_id).collect();

        for rule_id in [
            "SEC-SECRET-001",
            "GOSEC-HTTP-001",
            "GOSEC-CORS-001",
            "GOSEC-FILE-001",
            "GO-RESOURCE-002",
            "GO-HTTP-001",
            "GO-FUNC-001",
            "GO-TYPED-001",
        ] {
            assert!(rule_ids.contains(&rule_id), "missing {rule_id}");
        }
    }

    #[test]
    fn detects_broader_deterministic_finding_families() {
        let source = r#"package api
import "fmt"
var db *sql.DB
var cache = map[string]string{}
var webhookSecret = "super-secret-value"
func ProcessPayment(w http.ResponseWriter, r *http.Request, a string, b string, c string, d string, e string, f string) {
  query := fmt.Sprintf("SELECT * FROM users WHERE id = %s", r.URL.Query().Get("id"))
  resp, _ := http.Get("http://payments.internal")
  _ = resp
  file, _ := os.OpenFile("payment.log", os.O_CREATE, 0666)
  _ = file
  http.Redirect(w, r, r.URL.Query().Get("next"), http.StatusFound)
  fmt.Fprintf(w, r.URL.Query().Get("message"))
  db = nil
  cache["x"] = "y"
  panic("boom")
  ProcessPayment(w, r, a, b, c, d, e, f)
}
func background() {
  go func() {
    for {
    }
  }()
}
"#;

        let findings = analyze_file(&PathBuf::from("internal/api/payment_processor.go"), source);
        let rule_ids: Vec<&str> = findings.iter().map(|finding| finding.rule_id).collect();

        for rule_id in [
            "SEC-SECRET-001",
            "SEC-SQL-001",
            "GOSEC-HTTP-001",
            "GO-RESOURCE-001",
            "GO-RESOURCE-002",
            "SEC-REDIRECT-001",
            "SEC-XSS-001",
            "GO-GLOBAL-001",
            "GO-RACE-001",
            "GO-PANIC-001",
            "GO-RETRY-001",
            "GO-GOROUTINE-001",
        ] {
            assert!(rule_ids.contains(&rule_id), "missing {rule_id}");
        }
    }

    #[test]
    fn detects_exported_handler_without_context() {
        let source = r#"package server
func CreatePaymentHandler(input Input) error {
  return nil
}
"#;

        let findings = analyze_file(
            &PathBuf::from("internal/transport-inbound/grpc/server/create_payment.go"),
            source,
        );

        assert!(findings
            .iter()
            .any(|finding| finding.rule_id == "GO-CTX-001"));
    }

    #[test]
    fn ignores_safe_negative_controls() {
        let source = r#"package docs
import "net/http"
const docs = "http://example.test"
func helper(a string, b string) {
  _ = http.Client{Timeout: time.Second}
}
"#;

        let findings = analyze_file(&PathBuf::from("docs/example.go"), source);

        assert!(findings.is_empty());
    }

    #[test]
    fn ignores_secret_detector_control_text_and_test_fixtures() {
        let source = r#"package headgate
const SEC_PATTERN = "(auth|secret)"
func emit() {
  echo := "token may lack label permissions"
  _ = "token_budget=32000\n"
  _ = echo
}
"#;

        let findings = analyze_file(
            &PathBuf::from("tools/headgatectl/src/workflow_scripts.rs"),
            source,
        );
        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "SEC-SECRET-001"),
            "control text should not be treated as a hardcoded credential"
        );

        let test_fixture = r#"package payment
import "net/http"
func NewClient() *http.Client {
  return &http.Client{}
}
"#;
        let test_findings = analyze_file(
            &PathBuf::from("tools/headgatectl/tests/cli.rs"),
            test_fixture,
        );
        assert!(test_findings.is_empty());
    }

    #[test]
    fn ignores_config_keys_and_header_names_as_hardcoded_secrets() {
        let source = r#"package haiku
func configure(overrides map[string]interface{}, cfg *Config, req *http.Request) {
  if v, ok := overrides["max_tokens"].(float64); ok && v > 0 {
    cfg.MaxTokens = int(v)
  }
  req.Header.Set("x-api-key", cfg.APIKey)
}
"#;

        let findings = analyze_file(
            &PathBuf::from("internal/transport-outbound/ocr/haiku/client.go"),
            source,
        );

        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "SEC-SECRET-001"),
            "config keys and header names are not hardcoded secret values: {findings:?}"
        );
    }

    #[test]
    fn ignores_exported_constructors_without_context() {
        let source = r#"package quickbooks
func NewValidator(rules Rules) *Validator {
  return &Validator{rules: rules}
}
func NewExpenseAccountCandidateLoader(client Client) *ExpenseAccountCandidateLoader {
  return &ExpenseAccountCandidateLoader{client: client}
}
"#;

        let findings = analyze_file(
            &PathBuf::from("internal/transport-outbound/grpc/quickbooks/expense_accounts.go"),
            source,
        );

        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "GO-CTX-001"),
            "constructors should not require context.Context: {findings:?}"
        );
    }

    #[test]
    fn ignores_non_go_sources() {
        let source = r#"const apiKey = "super-secret-value";"#;

        let findings = analyze_file(
            &PathBuf::from("tools/headgatectl/src/preflight_rules.rs"),
            source,
        );

        assert!(findings.is_empty());
    }

    #[test]
    fn counts_method_parameters_after_receiver() {
        let source = r#"package payment
type Handler struct{}
func (h *Handler) ProcessPayment(ctx context.Context, a string, b string, c string, d string, e string, f string) error {
  return nil
}
"#;

        let findings = analyze_file(&PathBuf::from("internal/payment/handler.go"), source);

        assert!(findings
            .iter()
            .any(|finding| finding.rule_id == "GO-FUNC-001"));
    }

    #[test]
    fn ignores_adapter_selector_calls_with_matching_method_names() {
        let source = r#"package adapters
type customMarshaler struct {
  DefaultMarshaler interface{ Unmarshal([]byte, any) error }
}
func (m customMarshaler) Unmarshal(data []byte, value any) error {
  return m.DefaultMarshaler.Unmarshal(data, value)
}
type ConsumerGroup struct{ router interface{ Close() error } }
func (cg *ConsumerGroup) Close() error {
  return cg.router.Close()
}
type cardsClient struct{ client interface{ IssueCard(context.Context, *Request) (*Response, error) } }
func (c *cardsClient) IssueCard(ctx context.Context, request *Request) (*Response, error) {
  return c.client.IssueCard(ctx, request)
}
"#;

        let findings = analyze_file(&PathBuf::from("internal/adapters/client.go"), source);

        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "GO-RETRY-001"),
            "adapter selector calls should not be treated as recursion: {findings:?}"
        );
    }

    #[test]
    fn ignores_method_calling_package_function_with_same_name() {
        let source = r#"package logging
import "context"
type Logger struct{}
type LoggerAdapter struct{ logger *Logger }
func ToContext(ctx context.Context, logger *Logger) context.Context {
  return ctx
}
func (a *LoggerAdapter) ToContext(ctx context.Context) context.Context {
  return ToContext(ctx, a.logger)
}
"#;

        let findings = analyze_file(&PathBuf::from("internal/logging/adapter.go"), source);

        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "GO-RETRY-001"),
            "method-to-package function calls should not be treated as recursion: {findings:?}"
        );
    }

    #[test]
    fn detects_receiver_self_recursion() {
        let source = r#"package retry
type Worker struct{}
func (w *Worker) Run(ctx context.Context) error {
  return w.Run(ctx)
}
"#;

        let findings = analyze_file(&PathBuf::from("internal/retry/worker.go"), source);

        assert!(findings
            .iter()
            .any(|finding| finding.rule_id == "GO-RETRY-001"));
    }

    #[test]
    fn ignores_gqlgen_marshal_write_string_pattern() {
        let source = r#"package graph
type CardStatus string
func (cs CardStatus) MarshalGQL(w io.Writer) {
  _, _ = io.WriteString(w, strconv.Quote(string(cs)))
}
"#;

        let findings = analyze_file(&PathBuf::from("internal/graph/card_status.go"), source);

        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "GO-ERR-001"),
            "gqlgen MarshalGQL cannot return io.WriteString errors: {findings:?}"
        );
    }

    #[test]
    fn ignores_mock_and_generated_test_support_panics() {
        let mock_source = r#"package mocks
type MockAccountsPayable struct{}
func (_mock *MockAccountsPayable) CreateGmailScanRuleAuditEntry() error {
  panic("no return value specified for CreateGmailScanRuleAuditEntry")
}
"#;

        let mock_findings = analyze_file(
            &PathBuf::from("internal/commands/data/mocks/AccountsPayable.go"),
            mock_source,
        );

        assert!(
            mock_findings.is_empty(),
            "test-support mocks should not be treated as production code: {mock_findings:?}"
        );

        let generated_source = r#"// Code generated by mockery; DO NOT EDIT.
package data
func fail() {
  panic("generated fallback")
}
"#;

        let generated_findings = analyze_file(
            &PathBuf::from("internal/generated/ent/fundingattempt/fundingattempt.go"),
            generated_source,
        );

        assert!(
            generated_findings.is_empty(),
            "generated files should not produce deterministic production panic blockers: {generated_findings:?}"
        );
    }

    #[test]
    fn ignores_prometheus_collector_globals() {
        let source = r#"package metrics
var (
  VirtualCardUnusableEventsBlocked = promauto.NewCounterVec(
    prometheus.CounterOpts{Name: "unusable_events_blocked_total"},
    []string{"trigger", "reason"},
  )
  FundingAttemptPostCommitCommandPublishFailed = promauto.NewCounter(
    prometheus.CounterOpts{Name: "post_commit_command_publish_failed_total"},
  )
)
"#;

        let findings = analyze_file(
            &PathBuf::from("internal/metrics/virtual_card_metrics.go"),
            source,
        );

        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "GO-GLOBAL-001"
                    && finding.rule_id != "GO-RACE-001"),
            "Prometheus collector handles are concurrency-safe telemetry, not app mutable state: {findings:?}"
        );
    }

    #[test]
    fn ignores_immutable_lookup_map_reads() {
        let source = r#"package cards
var cardTransitions = map[CardStatus][]CardStatus{
  Active: {Blocked},
}
func CanTransition(cs CardStatus, target CardStatus) bool {
  transitions, exists := cardTransitions[cs]
  if !exists {
    return false
  }
  return len(transitions) > 0
}
"#;

        let findings = analyze_file(&PathBuf::from("internal/cards/card_status.go"), source);

        assert!(
            findings
                .iter()
                .all(|finding| finding.rule_id != "GO-GLOBAL-001"
                    && finding.rule_id != "GO-RACE-001"),
            "immutable lookup reads should not be treated as mutable global races: {findings:?}"
        );
    }

    #[test]
    fn is_analyzable_source_matches_analyze_file() {
        // Known-finding content: trips GOSEC-HTTP-001 whenever the rule engine runs.
        let finding_source = r#"package payment
const endpoint = "http://payments.internal"
"#;
        let generated_source =
            format!("// Code generated by protoc-gen-go. DO NOT EDIT.\n{finding_source}");

        let matrix: [(&str, &str); 6] = [
            ("internal/payment/client.go", finding_source),
            ("internal/payment/config.ts", finding_source),
            ("internal/payment/client_test.go", finding_source),
            ("internal/payment/client_mock.go", finding_source),
            ("internal/payment/client_generated.go", finding_source),
            ("internal/payment/types.go", generated_source.as_str()),
        ];

        for (path_text, contents) in matrix {
            let path = PathBuf::from(path_text);
            assert_eq!(
                is_analyzable_source(&path, contents),
                !analyze_file(&path, contents).is_empty(),
                "coverage predicate should match analysis behavior for {path_text}"
            );
        }
    }
}
