use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::env;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const MAX_POLICY_FILES: usize = 12;
const MAX_REFERENCES_PER_FAMILY: usize = 3;

fn context_dir() -> PathBuf {
    PathBuf::from(env::var("HEADGATE_CONTEXT_DIR").unwrap_or_else(|_| "/tmp".to_string()))
}

fn repo_context_file() -> PathBuf {
    context_dir().join("headgate_repo_context.json")
}

fn default_cache_dir() -> PathBuf {
    context_dir().join("headgate-repo-context-cache")
}

const POLICY_PATHS: &[&str] = &[
    ".headgate.yml",
    ".coderabbit.yaml",
    ".coderabbit.yml",
    "CLAUDE.md",
    "AGENTS.md",
    ".github/headgate/CLAUDE.md",
];

const RULES_DIR: &str = ".github/headgate/.claude/rules";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoContextInput {
    pub context_file: PathBuf,
    pub repo: String,
    pub head_sha: String,
    pub mode: String,
    pub root: PathBuf,
    pub cache_dir: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct RepoContextReport {
    pub status: String,
    pub cache_hit: bool,
    pub repo: String,
    pub head_sha: String,
    pub mode: String,
    pub policy_files: Vec<PolicySummary>,
    pub references: Vec<RepoReference>,
    pub estimated_bytes: usize,
    pub estimated_tokens: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct PolicySummary {
    pub path: String,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct RepoReference {
    pub family: String,
    pub path: String,
    pub line: usize,
    pub summary: String,
}

#[derive(Debug)]
pub enum RepoContextError {
    MissingEnv(&'static str),
    Io { path: PathBuf, source: io::Error },
    Json(serde_json::Error),
}

impl fmt::Display for RepoContextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnv(name) => write!(formatter, "{name} is required"),
            Self::Io { path, source } => write!(
                formatter,
                "failed to read or write {}: {source}",
                path.display()
            ),
            Self::Json(err) => write!(formatter, "failed to encode repository context: {err}"),
        }
    }
}

impl std::error::Error for RepoContextError {}

pub fn input_from_env() -> Result<RepoContextInput, RepoContextError> {
    Ok(RepoContextInput {
        context_file: PathBuf::from(required_env("CONTEXT_FILE")?),
        repo: required_env("GITHUB_REPOSITORY")?,
        head_sha: required_env("HEAD_SHA")?,
        mode: env::var("REPO_CONTEXT_MODE").unwrap_or_else(|_| "on".to_string()),
        root: env::var_os("GITHUB_WORKSPACE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".")),
        cache_dir: env::var_os("HEADGATE_REPO_CONTEXT_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(default_cache_dir),
    })
}

pub fn run_repo_context(input: &RepoContextInput) -> Result<RepoContextReport, RepoContextError> {
    if input.mode == "off" {
        let report = RepoContextReport {
            status: "disabled".to_string(),
            cache_hit: false,
            repo: input.repo.clone(),
            head_sha: input.head_sha.clone(),
            mode: input.mode.clone(),
            policy_files: Vec::new(),
            references: Vec::new(),
            estimated_bytes: 0,
            estimated_tokens: 0,
        };
        write_report(&report)?;
        return Ok(report);
    }

    fs::create_dir_all(&input.cache_dir).map_err(|source| RepoContextError::Io {
        path: input.cache_dir.clone(),
        source,
    })?;
    let cache_path = input
        .cache_dir
        .join(cache_key(&input.repo, &input.head_sha));
    let cache_report_path = input
        .cache_dir
        .join(cache_report_key(&input.repo, &input.head_sha));
    if cache_path.exists() {
        let markdown = fs::read_to_string(&cache_path).map_err(|source| RepoContextError::Io {
            path: cache_path.clone(),
            source,
        })?;
        append_markdown(&input.context_file, &markdown)?;
        let mut report = if cache_report_path.exists() {
            let raw =
                fs::read_to_string(&cache_report_path).map_err(|source| RepoContextError::Io {
                    path: cache_report_path.clone(),
                    source,
                })?;
            serde_json::from_str(&raw).map_err(RepoContextError::Json)?
        } else {
            build_report(input, &markdown, true)
        };
        report.status = "cached".to_string();
        report.cache_hit = true;
        write_report(&report)?;
        return Ok(report);
    }

    let policy_files = collect_policy_summaries(&input.root);
    let references = collect_references(&input.root);
    let markdown = render_markdown(&policy_files, &references);
    fs::write(&cache_path, &markdown).map_err(|source| RepoContextError::Io {
        path: cache_path,
        source,
    })?;
    append_markdown(&input.context_file, &markdown)?;

    let report = RepoContextReport {
        status: "ok".to_string(),
        cache_hit: false,
        repo: input.repo.clone(),
        head_sha: input.head_sha.clone(),
        mode: input.mode.clone(),
        estimated_bytes: markdown.len(),
        estimated_tokens: estimate_tokens(&markdown),
        policy_files,
        references,
    };
    let encoded = serde_json::to_string_pretty(&report).map_err(RepoContextError::Json)?;
    fs::write(&cache_report_path, encoded).map_err(|source| RepoContextError::Io {
        path: cache_report_path,
        source,
    })?;
    write_report(&report)?;
    Ok(report)
}

fn build_report(input: &RepoContextInput, markdown: &str, cache_hit: bool) -> RepoContextReport {
    RepoContextReport {
        status: "ok".to_string(),
        cache_hit,
        repo: input.repo.clone(),
        head_sha: input.head_sha.clone(),
        mode: input.mode.clone(),
        policy_files: Vec::new(),
        references: Vec::new(),
        estimated_bytes: markdown.len(),
        estimated_tokens: estimate_tokens(markdown),
    }
}

fn collect_policy_summaries(root: &Path) -> Vec<PolicySummary> {
    let mut paths = POLICY_PATHS.iter().map(PathBuf::from).collect::<Vec<_>>();

    let rules_dir = root.join(RULES_DIR);
    if let Ok(entries) = fs::read_dir(&rules_dir) {
        let mut rule_paths = entries
            .filter_map(Result::ok)
            .map(|entry| PathBuf::from(RULES_DIR).join(entry.file_name()))
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("md"))
            .collect::<Vec<_>>();
        rule_paths.sort();
        paths.extend(rule_paths);
    }

    paths
        .into_iter()
        .filter_map(|path| {
            let full_path = root.join(&path);
            let contents = fs::read_to_string(&full_path).ok()?;
            Some(PolicySummary {
                path: path.to_string_lossy().to_string(),
                summary: summarize_policy(&contents),
            })
        })
        .take(MAX_POLICY_FILES)
        .collect()
}

fn collect_references(root: &Path) -> Vec<RepoReference> {
    let mut refs = Vec::new();
    let files = go_files(root);
    refs.extend(find_family(
        &files,
        root,
        "sql",
        "Parameterized database access or transaction helper; prefer placeholders and context-aware execution.",
        |line| {
            let has_safe_db_pattern = line.contains("QueryContext(")
                || line.contains("ExecContext(")
                || line.contains("WithTx(ctx")
                || line.contains("WithTx(ctx,");
            has_safe_db_pattern && !line.contains("fmt.Sprintf")
        },
    ));
    refs.extend(find_family(
        &files,
        root,
        "resource_cleanup",
        "Resource cleanup pattern; close acquired resources on all paths.",
        |line| line.contains("defer ") && (line.contains(".Close()") || line.contains("cancel()")),
    ));
    refs.extend(find_family(
        &files,
        root,
        "context_timeout",
        "Context-aware external call or bounded timeout pattern.",
        |line| line.contains("NewRequestWithContext(") || line.contains("context.WithTimeout("),
    ));
    refs.extend(find_family(
        &files,
        root,
        "payment_state",
        "Payment or bill state transition guard; validate state before mutation.",
        |line| {
            line.contains("CanTransition(")
                || line.contains("TransitionStatus(")
                || line.contains("Validate()")
                    && (line.contains("Status") || line.contains("status"))
        },
    ));
    refs
}

fn go_files(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    collect_go_files(root, root, &mut result);
    result.sort();
    result
}

fn collect_go_files(root: &Path, current: &Path, result: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };

    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        if should_skip(relative) {
            continue;
        }
        if path.is_dir() {
            collect_go_files(root, &path, result);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("go") {
            result.push(relative.to_path_buf());
        }
    }
}

fn should_skip(relative: &Path) -> bool {
    let value = relative.to_string_lossy();
    value == ".git"
        || value.starts_with(".git/")
        || value.starts_with("internal/generated/")
        || value.starts_with("benchmarks/")
        || value.contains("/testdata/")
        || value.contains("/fixtures/")
        || value.contains("/vendor/")
        || value.ends_with("_test.go")
        || value.ends_with(".pb.go")
        || value.ends_with("_gen.go")
        || value.ends_with("_generated.go")
}

fn find_family<F>(
    files: &[PathBuf],
    root: &Path,
    family: &'static str,
    summary: &'static str,
    predicate: F,
) -> Vec<RepoReference>
where
    F: Fn(&str) -> bool,
{
    let mut seen = BTreeSet::new();
    let mut refs = Vec::new();
    for relative in files {
        let Ok(contents) = fs::read_to_string(root.join(relative)) else {
            continue;
        };
        for (index, line) in contents.lines().enumerate() {
            if refs.len() >= MAX_REFERENCES_PER_FAMILY {
                return refs;
            }
            if !predicate(line) {
                continue;
            }
            let key = relative.to_string_lossy().to_string();
            if !seen.insert(key.clone()) {
                continue;
            }
            refs.push(RepoReference {
                family: family.to_string(),
                path: key,
                line: index + 1,
                summary: summary.to_string(),
            });
            break;
        }
    }
    refs
}

fn render_markdown(policy_files: &[PolicySummary], references: &[RepoReference]) -> String {
    let mut out = String::new();
    out.push_str("\n### Repository Context\n");
    out.push_str("- **Use:** Reviewer-only evidence. Cite a policy or local safe implementation only when it materially helps the author fix a specific finding.\n");
    out.push_str("- **Comment budget:** Do not dump this section into GitHub comments.\n");
    out.push_str("\n#### Repo Policy\n");
    if policy_files.is_empty() {
        out.push_str("- No configured policy files found.\n");
    } else {
        for policy in policy_files {
            out.push_str(&format!("- `{}`: {}\n", policy.path, policy.summary));
        }
    }

    out.push_str("\n#### Similar Safe Implementations\n");
    if references.is_empty() {
        out.push_str("- No bounded safe implementation references found for SQL/resource/context/payment-state patterns.\n");
    } else {
        for reference in references {
            out.push_str(&format!(
                "- `{}` `{}`:{} - {}\n",
                reference.family, reference.path, reference.line, reference.summary
            ));
        }
    }
    out
}

fn summarize_policy(contents: &str) -> String {
    let mut summary = contents
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("---"))
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    if summary.is_empty() {
        summary = "Policy file present; no concise text summary extracted.".to_string();
    }
    summary.chars().take(280).collect()
}

fn append_markdown(path: &Path, markdown: &str) -> Result<(), RepoContextError> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|source| RepoContextError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    file.write_all(markdown.as_bytes())
        .map_err(|source| RepoContextError::Io {
            path: path.to_path_buf(),
            source,
        })
}

fn write_report(report: &RepoContextReport) -> Result<(), RepoContextError> {
    let path = repo_context_file();
    let encoded = serde_json::to_string_pretty(report).map_err(RepoContextError::Json)?;
    fs::write(&path, encoded).map_err(|source| RepoContextError::Io { path, source })
}

fn cache_key(repo: &str, head_sha: &str) -> String {
    let repo = repo.replace('/', "-");
    format!("{repo}-{head_sha}.md")
}

fn cache_report_key(repo: &str, head_sha: &str) -> String {
    let repo = repo.replace('/', "-");
    format!("{repo}-{head_sha}.json")
}

fn estimate_tokens(value: &str) -> usize {
    value.split_whitespace().count()
}

fn required_env(name: &'static str) -> Result<String, RepoContextError> {
    env::var(name).map_err(|_| RepoContextError::MissingEnv(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "headgatectl-repo-context-{name}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock should be after epoch")
                .as_nanos()
        ))
    }

    #[test]
    fn appends_policy_and_safe_references_with_cache_reuse() {
        let root = temp_dir("root");
        let cache = temp_dir("cache");
        fs::create_dir_all(root.join("internal/service")).expect("root should be created");
        fs::write(
            root.join(".headgate.yml"),
            "review_focus: |\n  Go service\nadditional_rules: |\n  wrap errors\n",
        )
        .expect("policy should be written");
        fs::write(
            root.join("internal/service/client.go"),
            "package service\n\nfunc run() {\n\tdefer resp.Body.Close()\n\t_ = http.NewRequestWithContext\n}\n",
        )
        .expect("go file should be written");

        let context_file = root.join("context.md");
        fs::write(&context_file, "base\n").expect("context should be writable");

        let input = RepoContextInput {
            context_file: context_file.clone(),
            repo: "owner/repo".to_string(),
            head_sha: "abc123".to_string(),
            mode: "on".to_string(),
            root: root.clone(),
            cache_dir: cache.clone(),
        };

        let first = run_repo_context(&input).expect("repo context should build");
        let second = run_repo_context(&input).expect("repo context should reuse cache");
        let contents = fs::read_to_string(&context_file).expect("context should be readable");

        assert_eq!(first.status, "ok");
        assert_eq!(second.status, "cached");
        assert!(second.cache_hit);
        assert_eq!(second.policy_files.len(), first.policy_files.len());
        assert_eq!(second.references.len(), first.references.len());
        assert!(contents.contains("### Repository Context"));
        assert!(contents.contains("`.headgate.yml`"));
        assert!(contents.contains("resource_cleanup"));

        fs::remove_dir_all(root).expect("root cleanup should succeed");
        fs::remove_dir_all(cache).expect("cache cleanup should succeed");
    }

    #[test]
    fn disabled_mode_writes_no_context() {
        let root = temp_dir("disabled-root");
        let cache = temp_dir("disabled-cache");
        fs::create_dir_all(&root).expect("root should be created");
        let context_file = root.join("context.md");
        fs::write(&context_file, "base\n").expect("context should be writable");

        let report = run_repo_context(&RepoContextInput {
            context_file: context_file.clone(),
            repo: "owner/repo".to_string(),
            head_sha: "abc123".to_string(),
            mode: "off".to_string(),
            root: root.clone(),
            cache_dir: cache,
        })
        .expect("disabled context should succeed");

        assert_eq!(report.status, "disabled");
        assert_eq!(
            fs::read_to_string(&context_file).expect("context should be readable"),
            "base\n"
        );

        fs::remove_dir_all(root).expect("root cleanup should succeed");
    }
}
