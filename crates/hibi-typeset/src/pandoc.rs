//! Convert alternate markup with the installed Pandoc executable.
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::process::Command;

use super::external::{MAX_SOURCE, Scratch, run};

pub fn pandoc_markdown(
    program: &Path,
    reader: &str,
    source: &str,
    moot: &dyn Fn() -> bool,
) -> Result<String, String> {
    const OUTPUT_LIMIT: u64 = 2 * 1024 * 1024;
    if source.len() > MAX_SOURCE {
        return Err("This document is larger than 2 MiB.".into());
    }
    // Never give the reader a workspace path, filters or an option inferred from its source.
    let scratch = Scratch::new().map_err(|err| err.to_string())?;
    fs::write(scratch.0.join("source.txt"), source).map_err(|err| err.to_string())?;
    let (status, stderr) = run(
        "Pandoc",
        Command::new(program).current_dir(&scratch.0).args([
            "--sandbox",
            "--from",
            reader,
            "--to=commonmark_x-raw_html",
            "--wrap=none",
            "--output=preview.md",
            "source.txt",
        ]),
        moot,
    )?;
    if !status.success() {
        let reason = stderr.trim();
        return Err(if reason.is_empty() {
            format!("Pandoc exited with {status}.")
        } else {
            format!("Pandoc couldn’t convert this document. {reason}")
        });
    }
    let mut result = String::new();
    File::open(scratch.0.join("preview.md"))
        .and_then(|file| file.take(OUTPUT_LIMIT + 1).read_to_string(&mut result))
        .map_err(|err| err.to_string())?;
    if result.len() as u64 > OUTPUT_LIMIT {
        return Err("The converted document is larger than 2 MiB.".into());
    }
    Ok(result)
}
