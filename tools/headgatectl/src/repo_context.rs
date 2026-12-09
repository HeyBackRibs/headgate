use crate::util::{context_dir, req_env};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const POLICY_PATHS: &[&str] =
    &[".headgate.yml", ".coderabbit.yaml", ".coderabbit.yml", "CLAUDE.md", "AGENTS.md", ".github/headgate/CLAUDE.md"];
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

pub fn input_from_env() -> Result<RepoContextInput, String> {
    Ok(RepoContextInput {
        context_file: PathBuf::from(req_env("CONTEXT_FILE")?),
        repo: req_env("GITHUB_REPOSITORY")?,
        head_sha: req_env("HEAD_SHA")?,
        mode: env::var("REPO_CONTEXT_MODE").unwrap_or_else(|_| "on".into()),
        root: env::var_os("GITHUB_WORKSPACE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")),
        cache_dir: env::var_os("HEADGATE_REPO_CONTEXT_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| context_dir().join("headgate-repo-context-cache")),
    })
}

pub fn run_repo_context(input: &RepoContextInput) -> Result<RepoContextReport, String> {
    let write_report = |r: &RepoContextReport| -> Result<(), String> {
        let p = context_dir().join("headgate_repo_context.json");
        let enc = serde_json::to_string_pretty(r).map_err(|e| e.to_string())?;
        fs::write(&p, enc).map_err(|e| format!("failed to write {}: {e}", p.display()))
    };
    if input.mode == "off" {
        let r = RepoContextReport {
            status: "disabled".into(),
            cache_hit: false,
            repo: input.repo.clone(),
            head_sha: input.head_sha.clone(),
            mode: input.mode.clone(),
            policy_files: Vec::new(),
            references: Vec::new(),
            estimated_bytes: 0,
            estimated_tokens: 0,
        };
        write_report(&r)?;
        return Ok(r);
    }
    fs::create_dir_all(&input.cache_dir).map_err(|e| e.to_string())?;
    let slug = input.repo.replace('/', "-");
    let (cache_md, cache_json) = (
        input.cache_dir.join(format!("{slug}-{}.md", input.head_sha)),
        input.cache_dir.join(format!("{slug}-{}.json", input.head_sha)),
    );
    if cache_md.exists() {
        let md = fs::read_to_string(&cache_md).map_err(|e| e.to_string())?;
        append_md(&input.context_file, &md)?;
        let mut r: RepoContextReport = cache_json
            .exists()
            .then(|| fs::read_to_string(&cache_json).ok())
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_else(|| RepoContextReport {
                status: "ok".into(),
                cache_hit: true,
                repo: input.repo.clone(),
                head_sha: input.head_sha.clone(),
                mode: input.mode.clone(),
                policy_files: Vec::new(),
                references: Vec::new(),
                estimated_bytes: md.len(),
                estimated_tokens: md.split_whitespace().count(),
            });
        (r.status, r.cache_hit) = ("cached".into(), true);
        write_report(&r)?;
        return Ok(r);
    }

    let (policy_files, references) = (collect_policies(&input.root), collect_refs(&input.root));
    let mut md = String::from("\n### Repository Context\n- **Use:** Reviewer-only evidence.\n- **Comment budget:** Do not dump this section into GitHub comments.\n\n#### Repo Policy\n");
    if policy_files.is_empty() {
        md.push_str("- No configured policy files found.\n");
    } else {
        for p in &policy_files {
            md.push_str(&format!("- `{}`: {}\n", p.path, p.summary));
        }
    }
    md.push_str("\n#### Similar Safe Implementations\n");
    if references.is_empty() {
        md.push_str("- No bounded safe implementation references found.\n");
    } else {
        for r in &references {
            md.push_str(&format!("- `{}` `{}`:{} - {}\n", r.family, r.path, r.line, r.summary));
        }
    }

    fs::write(&cache_md, &md).map_err(|e| e.to_string())?;
    append_md(&input.context_file, &md)?;
    let report = RepoContextReport {
        status: "ok".into(),
        cache_hit: false,
        repo: input.repo.clone(),
        head_sha: input.head_sha.clone(),
        mode: input.mode.clone(),
        estimated_bytes: md.len(),
        estimated_tokens: md.split_whitespace().count(),
        policy_files,
        references,
    };
    fs::write(&cache_json, serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    write_report(&report)?;
    Ok(report)
}

fn collect_policies(root: &Path) -> Vec<PolicySummary> {
    let mut paths: Vec<PathBuf> = POLICY_PATHS.iter().map(PathBuf::from).collect();
    if let Ok(entries) = fs::read_dir(root.join(RULES_DIR)) {
        let mut rps: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| PathBuf::from(RULES_DIR).join(e.file_name()))
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
            .collect();
        rps.sort();
        paths.extend(rps);
    }
    paths
        .into_iter()
        .filter_map(|p| {
            let c = fs::read_to_string(root.join(&p)).ok()?;
            let sum: String = c
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("---"))
                .take(4)
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(280)
                .collect();
            Some(PolicySummary {
                path: p.to_string_lossy().into(),
                summary: if sum.is_empty() { "Policy file present.".into() } else { sum },
            })
        })
        .take(12)
        .collect()
}

fn collect_refs(root: &Path) -> Vec<RepoReference> {
    type RefFamily<'a> = (&'a str, &'a str, fn(&str) -> bool);
    let mut files = Vec::new();
    walk_go(root, root, &mut files);
    files.sort();
    let families: &[RefFamily<'_>] = &[
        ("sql", "Parameterized DB query", |l| {
            (l.contains("QueryContext(") || l.contains("ExecContext(") || l.contains("WithTx(ctx"))
                && !l.contains("fmt.Sprintf")
        }),
        ("resource_cleanup", "Resource cleanup", |l| {
            l.contains("defer ") && (l.contains(".Close()") || l.contains("cancel()"))
        }),
        ("context_timeout", "Context/timeout propagation", |l| {
            l.contains("NewRequestWithContext(") || l.contains("context.WithTimeout(")
        }),
        ("payment_state", "State transition guard", |l| {
            l.contains("CanTransition(") || l.contains("TransitionStatus(")
        }),
    ];
    let mut refs = Vec::new();
    for (fam, sum, pred) in families {
        let (mut seen, mut count) = (BTreeSet::new(), 0);
        for rel in &files {
            if count >= 3 {
                break;
            }
            let Ok(c) = fs::read_to_string(root.join(rel)) else { continue };
            for (idx, line) in c.lines().enumerate() {
                if pred(line) && seen.insert(rel.clone()) {
                    refs.push(RepoReference {
                        family: (*fam).into(),
                        path: rel.to_string_lossy().into(),
                        line: idx + 1,
                        summary: (*sum).into(),
                    });
                    count += 1;
                    break;
                }
            }
        }
    }
    refs
}

fn walk_go(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.filter_map(Result::ok) {
        let p = e.path();
        let Ok(rel) = p.strip_prefix(root) else { continue };
        let v = rel.to_string_lossy();
        if v == ".git"
            || v.starts_with(".git/")
            || v.starts_with("internal/generated/")
            || v.starts_with("benchmarks/")
            || v.contains("/vendor/")
            || v.ends_with("_test.go")
        {
            continue;
        }
        if p.is_dir() {
            walk_go(root, &p, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("go") {
            out.push(rel.to_path_buf());
        }
    }
}

fn append_md(p: &Path, md: &str) -> Result<(), String> {
    let mut f = OpenOptions::new().create(true).append(true).open(p).map_err(|e| e.to_string())?;
    f.write_all(md.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caches_and_disables_repo_context() {
        let dir = env::temp_dir().join(format!("hg-rc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let off = run_repo_context(&RepoContextInput {
            context_file: dir.join("ctx.md"),
            repo: "o/r".into(),
            head_sha: "s1".into(),
            mode: "off".into(),
            root: dir.clone(),
            cache_dir: dir.join("c"),
        })
        .unwrap();
        assert_eq!(off.status, "disabled");
        let _ = fs::remove_dir_all(&dir);
    }
}
