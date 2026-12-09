use serde::Serialize;
use std::borrow::Cow;
use std::path::Path;

const PARAMETER_LIMIT: usize = 5;
const F_QUOTE: u8 = 1;
const F_DOT: u8 = 2;
const F_LPAREN: u8 = 4;
const F_EQ: u8 = 8;
const F_UNDER: u8 = 16;
const F_LBRACK: u8 = 32;
const F_DASH: u8 = 64;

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

const RULES: &[&str] = &[
    "GO-CTX-001|medium|medium|Exported handler or service method lacks context|Exported handler/service function does not accept context.Context.|Accept context.Context as the first parameter where repository patterns require cancellation and deadlines.",
    "GO-FUNC-001|medium|medium|Function parameter count exceeds threshold||Group related parameters into an input struct.",
    "GO-RETRY-001|high|medium|Recursive retry/control flow|Function appears to call itself, which is risky for retry control flow.|Use bounded loops with explicit retry limits and context cancellation.",
    "GO-RACE-001|high|medium|Unsynchronized global mutation|Mutable package-level state appears to be changed from executable code.|Avoid globals or protect shared state with synchronization.",
    "SEC-SECRET-001|critical|medium|Hardcoded secret-like value|Code contains a hardcoded credential or secret-like value.|Load secrets from the approved secret manager or environment wiring and avoid logging them.",
    "SEC-SQL-001|critical|high|Dynamic SQL construction|SQL is constructed dynamically from string interpolation or concatenation.|Use parameterized queries and allowlist dynamic identifiers such as ORDER BY columns.",
    "GOSEC-HTTP-001|high|high|Plaintext internal or payment HTTP endpoint|Sensitive service path uses plaintext HTTP.|Use HTTPS or an internal transport with authenticated encryption.",
    "SEC-REDIRECT-001|critical|medium|Redirect target controlled by request input|Redirect target appears to come directly from request input.|Allowlist redirect destinations or resolve them to internal routes.",
    "SEC-XSS-001|critical|medium|Request input reflected into response|Request input appears to be reflected into an HTTP response.|Escape output or render through a safe template context.",
    "GO-ERR-001|high|high|Ignored error result|An error result is ignored in executable code.|Check the error and return or log with a concrete reason.",
    "GO-RESOURCE-001|high|medium|HTTP response body may not be closed|HTTP response is created without a nearby Body.Close call.|Close response bodies with `defer resp.Body.Close()` after nil/error checks.",
    "GO-RESOURCE-002|high|medium|Opened file may not be closed|File handle is opened without a nearby Close call.|Close opened files with `defer file.Close()` after checking the open error.",
    "GOSEC-FILE-001|high|medium|Permissive sensitive file mode|Sensitive file is opened with group/world permissions.|Use the narrowest owner-only permission such as 0600 for sensitive logs or data.",
    "GO-PANIC-001|high|medium|Panic in production path|Production code appears to panic instead of returning an error.|Return an error with context so callers can handle the failure.",
    "GO-GOROUTINE-001|critical|medium|Unbounded goroutine loop|A goroutine appears to run an unbounded loop.|Use context cancellation, bounded retries, and clear exit conditions.",
    "GO-HTTP-001|high|high|HTTP client without timeout|HTTP client has no timeout and can hang indefinitely.|Set a non-zero Timeout or use a client factory that enforces deadlines.",
    "GO-HTTP-002|high|high|HTTP request without context|HTTP request is created without caller context.|Use `http.NewRequestWithContext` so cancellation and deadlines propagate.",
    "GO-DEPRECATED-001|medium|high|Deprecated ioutil usage|Code uses deprecated ioutil APIs.|Use the corresponding `io` or `os` package replacement.",
    "GO-TYPED-001|medium|high|Untyped map in sensitive path|Sensitive payment/audit/cache code uses an untyped string map.|Use a typed struct so required fields and redaction behavior are explicit.",
    "GOSEC-CORS-001|critical|high|Wildcard CORS origin with credentials|CORS allows any origin while credentials are enabled.|Return an allowlisted origin when credentials are enabled.",
    "GO-GLOBAL-001|high|medium|Mutable package-level state|Package-level mutable state can race across requests or retain sensitive data.|Inject dependencies through constructors and guard shared mutable state with synchronization.",
];

fn push_rule(out: &mut Vec<RuleFinding>, idx: usize, path: &str, line: usize, custom: Option<String>) {
    let mut ps = RULES[idx].splitn(6, '|');
    let (rule_id, severity, confidence, title, msg, remediation) = (
        ps.next().unwrap(),
        ps.next().unwrap(),
        ps.next().unwrap(),
        ps.next().unwrap(),
        ps.next().unwrap(),
        ps.next().unwrap(),
    );
    out.push(RuleFinding {
        rule_id,
        title,
        severity,
        confidence,
        path: path.into(),
        line,
        message: custom.unwrap_or_else(|| msg.into()),
        remediation,
    });
}

#[inline]
pub fn contains_icase(hay: &[u8], needle_lo: &[u8]) -> bool {
    let n = needle_lo.len();
    if n == 0 {
        return true;
    }
    if hay.len() < n {
        return false;
    }
    let (f0, fu, tail) = (needle_lo[0], needle_lo[0].to_ascii_uppercase(), &needle_lo[1..]);
    hay[..=hay.len() - n]
        .iter()
        .enumerate()
        .any(|(i, &b)| (b == f0 || b == fu) && hay[i + 1..i + n].eq_ignore_ascii_case(tail))
}
#[inline]
fn any_pipe_icase(hay: &[u8], pipe_lo: &[u8]) -> bool {
    pipe_lo.split(|&b| b == b'|').any(|n| contains_icase(hay, n))
}
#[inline]
fn ends_icase(hay: &[u8], sfx_lo: &[u8]) -> bool {
    hay.len() >= sfx_lo.len() && hay[hay.len() - sfx_lo.len()..].eq_ignore_ascii_case(sfx_lo)
}

#[inline]
pub fn is_analyzable_path_str(p: &str) -> bool {
    let b = p.as_bytes();
    ends_icase(b, b".go")
        && !any_pipe_icase(b, b"/tests/|/testdata/|/mocks/|/mock/|/internal/generated/")
        && !(b.len() >= 19 && b[..19].eq_ignore_ascii_case(b"internal/generated/"))
        && ![b"_test.go".as_slice(), b"_mock.go", b"_mocks.go", b"_generated.go", b".generated.go"]
            .iter()
            .any(|s| ends_icase(b, s))
        && !b
            .rsplit(|&c| c == b'/' || c == b'\\')
            .next()
            .is_some_and(|f| f.len() >= 5 && f[..5].eq_ignore_ascii_case(b"mock_"))
}
pub fn is_analyzable_source(path: &Path, contents: &str) -> bool {
    is_analyzable_path_str(&path.to_string_lossy()) && !has_generated_marker(contents)
}
pub fn analyze_file(path: &Path, contents: &str) -> Vec<RuleFinding> {
    let mut scratch = Vec::new();
    analyze_file_with_buf(path, contents, &mut scratch).1
}
pub fn analyze_file_with_buf<'a>(path: &Path, contents: &'a str, lines: &mut Vec<&'a str>) -> (bool, Vec<RuleFinding>) {
    let path_cow = path.to_string_lossy();
    if !is_analyzable_path_str(&path_cow) {
        return (false, Vec::new());
    }
    analyze_checked_file_with_buf(&path_cow, contents, lines)
}

#[inline]
fn check_ctx_fn(req_ctx: bool, name: Option<&str>, sig: &str, pt: &str, ln: usize, fnd: &mut Vec<RuleFinding>) {
    if req_ctx
        && !sig.contains("context.Context")
        && name.is_some_and(|n| n.as_bytes().first().is_some_and(u8::is_ascii_uppercase) && !n.starts_with("New"))
    {
        push_rule(fnd, 0, pt, ln, None);
    }
}
#[inline]
fn param_msg() -> String {
    format!("Function has more than {PARAMETER_LIMIT} parameters, which makes call sites error-prone.")
}

pub fn analyze_checked_file_with_buf<'a>(
    pt: &str,
    contents: &'a str,
    lines: &mut Vec<&'a str>,
) -> (bool, Vec<RuleFinding>) {
    if has_generated_marker(contents) {
        return (false, Vec::new());
    }
    let pb = pt.as_bytes();
    let sens = any_pipe_icase(pb, b"payment|billing|payout|transfer|transaction|auth|security|audit|cache|secret");
    let req_ctx =
        any_pipe_icase(pb, b"internal/handlers|internal/commands|internal/queries|internal/grpc|internal/api|server");

    lines.clear();
    lines.extend(contents.lines());
    let (mut fnd, mut pkg, mut in_var, mut globals) = (Vec::new(), true, false, Vec::<MutGlobal<'_>>::new());
    let (mut cors_line, mut cors_cred) = (None, false);
    let (mut afn, mut fdepth, mut fentered, mut fstart) = (None::<ActiveFn<'a>>, 0i32, false, 0usize);

    for (i, &line) in lines.iter().enumerate() {
        let (tr, lb, ln) = (line.trim_start(), line.as_bytes(), i + 1);
        macro_rules! rule {
            ($idx:expr) => {
                push_rule(&mut fnd, $idx, pt, ln, None)
            };
        }
        let (mut opens, mut closes, mut commas, mut flags) = (0i32, 0i32, 0usize, 0u8);
        for &b in lb {
            match b {
                b'{' => opens += 1,
                b'}' => closes += 1,
                b',' => commas += 1,
                b'"' | b'\'' | b'`' => flags |= F_QUOTE,
                b'.' => flags |= F_DOT,
                b'(' => flags |= F_LPAREN,
                b'=' => flags |= F_EQ,
                b'_' => flags |= F_UNDER,
                b'[' => flags |= F_LBRACK,
                b'-' => flags |= F_DASH,
                _ => {}
            }
        }
        let mut line_marshal = false;

        if tr.starts_with("func ") {
            pkg = false;
            if opens == 1 && closes == 0 && tr.trim_end().ends_with('{') {
                if commas >= PARAMETER_LIMIT && count_params(tr) > PARAMETER_LIMIT {
                    push_rule(&mut fnd, 1, pt, ln, Some(param_msg()));
                }
                if req_ctx && !tr.contains("context.Context") {
                    check_ctx_fn(true, fn_name(tr), tr, pt, ln, &mut fnd);
                }
                afn = Some(ActiveFn {
                    header: Some(tr),
                    name: None,
                    recv: None,
                    parsed: false,
                    start_line: ln,
                    rec: false,
                });
                (fdepth, fentered, fstart) = (1, true, i);
                if sens
                    && (flags & F_LBRACK) != 0
                    && (line.contains("map[string]interface{}") || line.contains("map[string]any"))
                {
                    rule!(18);
                }
                continue;
            } else if opens > 0 && opens <= closes {
                if commas >= PARAMETER_LIMIT && count_params(tr) > PARAMETER_LIMIT {
                    push_rule(&mut fnd, 1, pt, ln, Some(param_msg()));
                }
                if req_ctx || ((flags & (F_EQ | F_UNDER)) == (F_EQ | F_UNDER) && line.contains("io.WriteString")) {
                    let n = fn_name(tr);
                    line_marshal = n == Some("MarshalGQL");
                    check_ctx_fn(req_ctx, n, tr, pt, ln, &mut fnd);
                }
                afn = None;
            } else {
                let sig = (opens == 0).then(|| collect_signature(lines, i));
                let (name_cow, recv_cow, has_ctx, pcnt): (Option<Cow<'a, str>>, Option<Cow<'a, str>>, bool, usize) =
                    match sig.as_deref() {
                        Some(s) => (
                            fn_name(s).map(|x| Cow::Owned(x.into())),
                            fn_recv(s).map(|x| Cow::Owned(x.into())),
                            !req_ctx || s.contains("context.Context"),
                            count_params(s),
                        ),
                        None => (
                            fn_name(tr).map(Cow::Borrowed),
                            fn_recv(tr).map(Cow::Borrowed),
                            !req_ctx || tr.contains("context.Context"),
                            if commas >= PARAMETER_LIMIT { count_params(tr) } else { 0 },
                        ),
                    };
                line_marshal = name_cow.as_deref() == Some("MarshalGQL");
                if !has_ctx {
                    check_ctx_fn(true, name_cow.as_deref(), "", pt, ln, &mut fnd);
                }
                if pcnt > PARAMETER_LIMIT {
                    push_rule(&mut fnd, 1, pt, ln, Some(param_msg()));
                }
                afn = name_cow.map(|n| ActiveFn {
                    header: (opens > 0).then_some(tr),
                    name: Some(n),
                    recv: recv_cow,
                    parsed: true,
                    start_line: ln,
                    rec: false,
                });
                (fdepth, fentered, fstart) = (opens - closes, opens > 0, i);
            }
        } else if let Some(af) = afn.as_mut() {
            if i > fstart && i - fstart < 80 && !af.rec && (flags & F_LPAREN) != 0 {
                af.ensure_parsed();
                if let Some(ref name) = af.name {
                    let code = line.split("//").next().unwrap_or("");
                    let hit = match af.recv.as_deref().filter(|r| !r.is_empty() && *r != "_") {
                        Some(r) => contains_recv_call(code, r, name),
                        None if af.recv.is_none() => contains_ident_suffix(code, name, "("),
                        None => false,
                    };
                    if hit {
                        af.rec = true;
                        push_rule(&mut fnd, 2, pt, af.start_line, None);
                    }
                }
            }
            if opens > 0 {
                fentered = true;
            }
            fdepth += opens - closes;
            if fentered && fdepth <= 0 {
                afn = None;
            }
        }

        if pkg {
            if in_var {
                if tr.starts_with(')') {
                    in_var = false;
                } else if let Some(g) = mut_global(tr, ln) {
                    globals.push(g);
                }
            } else if let Some(decl) = tr.strip_prefix("var ").map(str::trim_start) {
                if decl.starts_with('(') {
                    in_var = true;
                } else if let Some(g) = mut_global(decl, ln) {
                    globals.push(g);
                }
            }
        } else if !globals.is_empty() {
            for g in &mut globals {
                if is_global_write(tr, g.name) {
                    g.write_seen = true;
                    rule!(3);
                }
            }
        }

        if (flags & F_QUOTE) != 0 {
            if ((flags & F_EQ) != 0 || any_pipe_icase(lb, b"set(|setenv("))
                && has_secret_kw(lb)
                && quoted_min_len(line, 8)
                && !secret_neg(line, lb)
            {
                rule!(4);
            }
            if (line.contains("fmt.Sprintf") || line.contains(" + ") || line.contains("${"))
                && any_pipe_icase(lb, b"select |insert |update |delete |order by")
            {
                rule!(5);
            }
            if sens && line.contains("http://") {
                rule!(6);
            }
        }
        if (flags & F_DASH) != 0 && line.contains("Access-Control-Allow-") {
            if cors_line.is_none() && line.contains("Access-Control-Allow-Origin") && line.contains('*') {
                cors_line = Some(ln);
            }
            if !cors_cred
                && line.contains("Access-Control-Allow-Credentials")
                && (line.contains("true") || line.contains("True"))
            {
                cors_cred = true;
            }
        }
        if (flags & F_LPAREN) != 0 {
            if (flags & F_DOT) != 0 {
                if line.contains("http.Redirect")
                    && (line.contains("URL.Query()") || line.contains("FormValue(") || line.contains("Query().Get("))
                {
                    rule!(7);
                }
                if (line.contains("fmt.Fprintf") || line.contains("Write("))
                    && (line.contains("URL.Query()") || line.contains("Query().Get("))
                {
                    rule!(8);
                }
                if (line.contains(".Do(") || line.contains("http.Get("))
                    && !lines[i..].iter().take(12).any(|l| l.contains("Body.Close"))
                {
                    rule!(10);
                }
                if line.contains("os.OpenFile") {
                    if !lines[i..].iter().take(12).any(|l| l.contains(".Close()")) {
                        rule!(11);
                    }
                    if sens && ["0666", "0777", "0o666", "0o777", "fs.ModePerm"].iter().any(|p| line.contains(p)) {
                        rule!(12);
                    }
                }
                if line.contains("http.NewRequest(") {
                    rule!(16);
                }
            }
            if line.contains("panic(") {
                rule!(13);
            }
            if line.contains("go func") && lines[i..].iter().take(12).any(|l| l.contains("for {")) {
                rule!(14);
            }
        }
        if (flags & F_DOT) != 0 {
            if opens > 0 && line.contains("http.Client{") && !block_has(lines, i, "Timeout:") {
                rule!(15);
            }
            if line.contains("ioutil.") {
                rule!(17);
            }
        }
        if (flags & (F_EQ | F_UNDER)) == (F_EQ | F_UNDER)
            && ignored_err(line)
            && !(line.contains("io.WriteString")
                && (line_marshal
                    || afn.as_mut().is_some_and(|f| {
                        f.ensure_parsed();
                        f.name.as_deref() == Some("MarshalGQL")
                    })))
        {
            rule!(9);
        }
        if sens
            && (flags & F_LBRACK) != 0
            && (line.contains("map[string]interface{}") || line.contains("map[string]any"))
        {
            rule!(18);
        }
    }
    if let (Some(ln), true) = (cors_line, cors_cred) {
        push_rule(&mut fnd, 19, pt, ln, None);
    }
    for g in globals {
        if g.risky || g.write_seen {
            push_rule(&mut fnd, 20, pt, g.line, None);
        }
    }
    (true, fnd)
}

struct ActiveFn<'a> {
    header: Option<&'a str>,
    name: Option<Cow<'a, str>>,
    recv: Option<Cow<'a, str>>,
    parsed: bool,
    start_line: usize,
    rec: bool,
}
impl<'a> ActiveFn<'a> {
    #[inline]
    fn ensure_parsed(&mut self) {
        if !self.parsed {
            self.parsed = true;
            if let Some(h) = self.header {
                self.name = fn_name(h).map(Cow::Borrowed);
                self.recv = fn_recv(h).map(Cow::Borrowed);
            }
        }
    }
}
struct MutGlobal<'a> {
    name: &'a str,
    line: usize,
    risky: bool,
    write_seen: bool,
}

fn mut_global(decl: &str, line: usize) -> Option<MutGlobal<'_>> {
    if !decl
        .as_bytes()
        .iter()
        .any(|&b| matches!(b, b'[' | b'*' | b'c' | b'C' | b'p' | b'P' | b's' | b'S' | b'a' | b'A' | b't' | b'T'))
    {
        return None;
    }
    let code = decl.split("//").next()?.trim();
    let cb = code.as_bytes();
    if cb.is_empty()
        || any_pipe_icase(cb, b"promauto.new|prometheus.new")
        || (!any_pipe_icase(cb, b"map[|*sql.db|counter") && !has_secret_kw(cb))
    {
        return None;
    }
    let name = code.split(|c: char| c.is_whitespace() || c == '=').next()?.trim();
    let nb = name.as_bytes();
    if nb.is_empty() || !(nb[0] == b'_' || nb[0].is_ascii_alphabetic()) || !nb[1..].iter().copied().all(is_id_byte) {
        return None;
    }
    Some(MutGlobal {
        name,
        line,
        risky: any_pipe_icase(cb, b"*sql.db")
            || any_pipe_icase(nb, b"cache|counter")
            || has_secret_kw(cb)
            || has_secret_kw(nb),
        write_seen: false,
    })
}
fn is_global_write(line: &str, g: &str) -> bool {
    let code = line.split("//").next().unwrap_or("").trim();
    if code.is_empty() {
        return false;
    }
    if contains_ident_suffix(code, g, "++")
        || contains_ident_suffix(code, g, "--")
        || ["delete(", "clear("].iter().any(|fp| code.strip_prefix(fp).is_some_and(|a| a.trim_start().starts_with(g)))
    {
        return true;
    }
    let b = code.as_bytes();
    let Some(eq) = (0..b.len()).find(|&i| {
        b[i] == b'='
            && !i.checked_sub(1).is_some_and(|j| matches!(b[j], b':' | b'=' | b'!' | b'<' | b'>'))
            && !matches!(b.get(i + 1).copied(), Some(b'=' | b'>'))
    }) else {
        return false;
    };
    code[..eq].trim().trim_end_matches(['+', '-', '*', '/', '%', '&', '|', '^']).trim().split(',').any(|p| {
        let p = p.trim().trim_start_matches('*').trim();
        p == g || p.strip_prefix(g).is_some_and(|r| r.trim_start().starts_with('['))
    })
}
fn contains_ident_suffix(line: &str, ident: &str, suffix: &str) -> bool {
    let (b, mut off) = (line.as_bytes(), 0);
    while let Some(idx) = line[off..].find(ident) {
        let pos = off + idx;
        if (pos == 0 || (!is_id_byte(b[pos - 1]) && b[pos - 1] != b'.'))
            && line[pos + ident.len()..].starts_with(suffix)
        {
            return true;
        }
        off = pos + 1;
    }
    false
}
fn contains_recv_call(line: &str, recv: &str, name: &str) -> bool {
    let mut off = 0;
    while let Some(idx) = line[off..].find(recv) {
        let a = &line[off + idx + recv.len()..];
        if a.starts_with('.') && a[1..].starts_with(name) && a[1 + name.len()..].starts_with('(') {
            return true;
        }
        off += idx + 1;
    }
    false
}
#[inline]
fn is_id_byte(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric()
}
fn collect_signature(lines: &[&str], start: usize) -> String {
    let mut s = String::new();
    for line in &lines[start..] {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(line.trim());
        if line.contains('{') {
            break;
        }
    }
    s
}
fn fn_recv(sig: &str) -> Option<&str> {
    let a = sig.strip_prefix("func ")?.strip_prefix('(')?;
    a[..a.find(')')?].split_whitespace().next()
}
fn fn_name(sig: &str) -> Option<&str> {
    let a = sig.strip_prefix("func ")?;
    let r = if a.starts_with('(') { a[a.find(')')? + 1..].trim_start() } else { a };
    let n = r.split('(').next()?.trim();
    (!n.is_empty()).then_some(n)
}
fn count_params(sig: &str) -> usize {
    let Some(a) = sig.strip_prefix("func ") else { return 0 };
    let off = if a.starts_with('(') { 5 + a.find(')').unwrap_or(0) + 1 } else { 5 };
    let Some(ps) = sig[off..].find('(').map(|i| off + i) else { return 0 };
    let Some(pe) = sig[ps + 1..].find(')') else { return 0 };
    let inner = sig[ps + 1..ps + 1 + pe].trim();
    if inner.is_empty() {
        0
    } else {
        inner.split(',').count()
    }
}
fn block_has(lines: &[&str], start: usize, needle: &str) -> bool {
    let mut d = 0i32;
    for l in lines[start..].iter().take(12) {
        if l.contains(needle) {
            return true;
        }
        d += l.bytes().filter(|&b| b == b'{').count() as i32 - l.bytes().filter(|&b| b == b'}').count() as i32;
        if d <= 0 && l.contains('}') {
            break;
        }
    }
    false
}
#[inline]
fn ignored_err(l: &str) -> bool {
    ["_, _ :=", ", _ :=", ", _ =", "_ = json.", "_ = ioutil.", "_ = io."].iter().any(|p| l.contains(p))
}
fn secret_neg(line: &str, lb: &[u8]) -> bool {
    any_pipe_icase(lb, b"token_budget|token budget|\"max_tokens\"|sec_pattern|secret pattern|secret-like|secret manager|github_token|gh_token|token may lack|${{ secrets.")
        || (any_pipe_icase(lb, b".set(\"x-api-key\"|.set(\"authorization\"|.set(\"proxy-authorization\"")
            && line.split_once(',').is_some_and(|(_, v)| !matches!(v.trim_start().as_bytes().first(), Some(b'"' | b'`' | b'\''))))
}
#[inline]
fn has_secret_kw(b: &[u8]) -> bool {
    any_pipe_icase(b, b"password|secret|api_key|apikey|token|private_key")
}
fn has_generated_marker(contents: &str) -> bool {
    contents
        .lines()
        .take(5)
        .any(|l| contains_icase(l.as_bytes(), b"code generated") && contains_icase(l.as_bytes(), b"do not edit"))
}
fn quoted_min_len(line: &str, min_len: usize) -> bool {
    ['"', '`', '\''].iter().any(|&q| {
        let mut p = line.split(q);
        while p.next().is_some() {
            if p.next().is_some_and(|v| v.len() >= min_len) {
                return true;
            }
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn rules(path: &str, code: &str) -> Vec<String> {
        analyze_file(&PathBuf::from(path), code).into_iter().map(|f| f.rule_id.into()).collect()
    }
    #[test]
    fn emits_all_21_rules_with_negative_controls() {
        let code = "package payment\nvar cacheData = map[string]string{}\nvar globalApiKey = \"\"\nvar safeMetric = promauto.NewCounter(prometheus.CounterOpts{Name: \"x\"})\nfunc CreatePayment(a, b, c, d, e, f string) error {\n\tsecret := \"super-secret-value\"\n\ttokenBudget := \"token_budget=12345678\"\n\treq.Header.Set(\"Authorization\", headerValue)\n\tq := fmt.Sprintf(\"SELECT * FROM bills WHERE id = '%s'\", a)\n\turl := \"http://payments.internal/v1\"\n\tw.Header().Set(\"Access-Control-Allow-Origin\", \"*\")\n\tw.Header().Set(\"Access-Control-Allow-Credentials\", \"true\")\n\thttp.Redirect(w, r, r.URL.Query().Get(\"next\"), 302)\n\tfmt.Fprintf(w, \"%s\", r.URL.Query().Get(\"q\"))\n\tcacheData[a] = b\n\tval, _ := doThing()\n\t_ = val\n\tresp, _ := http.Get(url)\n\t_ = resp\n\tf1, _ := os.OpenFile(\"key.pem\", os.O_CREATE, 0666)\n\t_ = f1\n\tclient := &http.Client{}\n\t_, _ = client, http.NewRequest(\"GET\", url, nil)\n\tioutil.ReadAll(r.Body)\n\tvar m map[string]any\n\t_ = m\n\tgo func() {\n\t\tfor {\n\t\t\tbreak\n\t\t}\n\t}()\n\tif a != \"\" { return CreatePayment(a, b, c, d, e, f) }\n\tpanic(\"boom\")\n}\nfunc (s *Srv) MarshalGQL(w io.Writer) { _, _ = io.WriteString(w, \"null\") }\n";
        let hit = rules("internal/api/payment/handler.go", code);
        for exp in [
            "SEC-SECRET-001",
            "SEC-SQL-001",
            "GOSEC-HTTP-001",
            "GOSEC-CORS-001",
            "SEC-REDIRECT-001",
            "SEC-XSS-001",
            "GO-RACE-001",
            "GO-GLOBAL-001",
            "GO-ERR-001",
            "GO-RESOURCE-001",
            "GO-RESOURCE-002",
            "GOSEC-FILE-001",
            "GO-PANIC-001",
            "GO-RETRY-001",
            "GO-GOROUTINE-001",
            "GO-HTTP-001",
            "GO-HTTP-002",
            "GO-DEPRECATED-001",
            "GO-CTX-001",
            "GO-FUNC-001",
            "GO-TYPED-001",
        ] {
            assert!(hit.iter().any(|r| r == exp), "missing {exp} in {hit:?}");
        }
        assert_eq!(
            (
                hit.iter().filter(|r| *r == "SEC-SECRET-001").count(),
                hit.iter().filter(|r| *r == "GO-GLOBAL-001").count()
            ),
            (1, 2)
        );
        assert!(
            rules("internal/api/payment/handler_test.go", code).is_empty()
                && rules("internal/api/mocks/client.go", code).is_empty()
        );
        assert!(
            rules("internal/api/gen.go", "// Code generated; DO NOT EDIT.\npackage p\n").is_empty()
                && rules("web/App.tsx", code).is_empty()
        );
    }
    #[test]
    fn http_client_with_timeout_is_clean() {
        assert!(
            rules("internal/client.go", "package x\nfunc f() { _ = &http.Client{Timeout: time.Second} }\n").is_empty()
        );
    }
}
