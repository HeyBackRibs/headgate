use std::env;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub fn resolve_output_path(explicit_path: Option<PathBuf>) -> Option<PathBuf> {
    explicit_path.or_else(|| env::var_os("GITHUB_OUTPUT").map(PathBuf::from))
}

pub fn append_outputs(path: impl AsRef<Path>, outputs: &[(String, String)]) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;

    for (name, value) in outputs {
        writeln!(file, "{name}={value}")?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn appends_name_value_lines() {
        let path = env::temp_dir().join(format!(
            "headgatectl-output-{}.txt",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock should be after epoch")
                .as_nanos()
        ));

        append_outputs(
            &path,
            &[
                ("command".to_string(), "prepare".to_string()),
                ("status".to_string(), "scaffolded".to_string()),
            ],
        )
        .expect("outputs should be written");

        let contents = fs::read_to_string(&path).expect("output file should be readable");
        fs::remove_file(&path).expect("output file should be removed");

        assert_eq!(contents, "command=prepare\nstatus=scaffolded\n");
    }
}
