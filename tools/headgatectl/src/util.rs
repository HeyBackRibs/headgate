use serde::de::DeserializeOwned;
use serde_json::Value;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const BOT_LOGIN: &str = "headgate-code-reviewer[bot]";

pub fn req_env(k: &str) -> Result<String, String> {
    env::var(k).ok().filter(|s| !s.is_empty()).ok_or_else(|| format!("{k} is required"))
}
pub fn env_opt(k: &str) -> Option<String> {
    env::var(k).ok().filter(|s| !s.is_empty())
}
pub fn env_json<T: DeserializeOwned>(k: &str) -> Result<Option<T>, String> {
    env::var(k).ok().map(|r| serde_json::from_str(&r).map_err(|e| format!("failed to parse JSON: {e}"))).transpose()
}
pub fn context_dir() -> PathBuf {
    PathBuf::from(env_opt("HEADGATE_CONTEXT_DIR").unwrap_or_else(|| "/tmp".into()))
}
pub fn jstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
pub fn jptr<'a>(v: &'a Value, ptr: &str) -> &'a str {
    v.pointer(ptr).and_then(Value::as_str).unwrap_or("")
}
pub fn write_str(p: impl AsRef<Path>, s: &str) -> Result<(), String> {
    fs::write(p.as_ref(), s).map_err(|e| format!("failed to write {}: {e}", p.as_ref().display()))
}
pub fn is_blocking_sev(v: &Value) -> bool {
    matches!(jstr(v, "severity").to_ascii_lowercase().as_str(), "critical" | "high")
}
pub fn bot_head(r: &Value, head_sha: &str) -> bool {
    jptr(r, "/user/login") == BOT_LOGIN && jstr(r, "commit_id") == head_sha
}

pub fn cmd_ok(prog: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(prog).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

pub fn gh_api_bytes(args: &[&str], stdin_data: Option<&str>) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("gh");
    cmd.arg("api")
        .args(args)
        .stdin(if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("failed to execute gh api: {e}"))?;
    if let Some(input) = stdin_data {
        if let Some(mut sin) = child.stdin.take() {
            let _ = sin.write_all(input.as_bytes());
        }
    }
    let out = child.wait_with_output().map_err(|e| format!("failed to execute gh api: {e}"))?;
    if !out.status.success() {
        return Err(format!("gh api failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(out.stdout)
}

pub fn gh_json<T: DeserializeOwned>(args: &[&str]) -> Result<T, String> {
    let out = Command::new("gh").args(args).output().map_err(|e| format!("gh failed: {e}"))?;
    if !out.status.success() {
        return Err(format!("gh api failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("failed to parse JSON: {e}"))
}

pub fn fetch_paginated(endpoint: &str) -> Result<Vec<Value>, String> {
    let bytes = gh_api_bytes(&[endpoint, "--paginate", "--slurp"], None)?;
    let pages: Vec<Vec<Value>> =
        serde_json::from_slice(&bytes).map_err(|e| format!("failed parsing {endpoint}: {e}"))?;
    Ok(pages.into_iter().flatten().collect())
}

pub fn extract_fence_blocks<'a>(body: &'a str, marker: &str, close: &str) -> Vec<&'a str> {
    let (mut out, mut rest) = (Vec::new(), body);
    while let Some(s) = rest.find(marker) {
        let after = &rest[s + marker.len()..];
        let Some(e) = after.find(close) else {
            out.push(after.trim());
            break;
        };
        out.push(after[..e].trim());
        rest = &after[e + close.len()..];
    }
    out
}
