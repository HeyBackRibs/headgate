use std::env;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub fn resolve_output_path(explicit: Option<PathBuf>) -> Option<PathBuf> {
    explicit.or_else(|| env::var_os("GITHUB_OUTPUT").map(PathBuf::from))
}

pub fn append_outputs(path: impl AsRef<Path>, outputs: &[(String, String)]) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    for (k, v) in outputs {
        writeln!(file, "{k}={v}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_name_value_lines() {
        let p = env::temp_dir().join(format!("hg-out-{}.txt", std::process::id()));
        append_outputs(&p, &[("command".into(), "prepare".into()), ("status".into(), "ok".into())]).unwrap();
        let c = std::fs::read_to_string(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!(c, "command=prepare\nstatus=ok\n");
    }
}
