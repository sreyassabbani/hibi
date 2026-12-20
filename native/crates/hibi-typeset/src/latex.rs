//! Compile the current LaTeX source through an installed Tectonic.

use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::Command;

use crate::external::{MAX_SOURCE, Project, Scratch, run, stage};

pub fn latex_pdf(
    program: &Path,
    source: &str,
    project: &Project,
    max_bytes: usize,
    moot: &dyn Fn() -> bool,
) -> Result<Vec<u8>, String> {
    if source.len() > MAX_SOURCE {
        return Err("This LaTeX document is too large to preview.".into());
    }
    let failed = |err: io::Error| format!("Tectonic couldn’t create a PDF. {err}");
    let scratch = Scratch::new().map_err(failed)?;
    let root = scratch.0.join("project");
    let output = scratch.0.join("output");
    fs::create_dir(&root).map_err(failed)?;
    fs::create_dir(&output).map_err(failed)?;
    let name = Path::new(&project.entry)
        .file_name()
        .map_or_else(|| "hibi.tex".into(), |name| name.to_string_lossy());
    let entry = stage(&root, project, &name, source).map_err(failed)?;
    let mut command = Command::new(program);
    command
        .args(["-X", "compile", "--untrusted", "--outdir"])
        .arg(&output)
        .arg(&entry)
        .env("TECTONIC_UNTRUSTED_MODE", "1")
        .current_dir(entry.parent().unwrap_or(&root));
    let (status, stderr) = run("Tectonic", &mut command, moot)?;
    if !status.success() {
        let printable = stderr.replace(&root.to_string_lossy().to_string(), "");
        let diagnostic = printable.trim();
        return Err(if diagnostic.is_empty() {
            format!("Tectonic stopped without producing a PDF ({status}).")
        } else {
            diagnostic.to_owned()
        });
    }
    let file = output.join(name.as_ref()).with_extension("pdf");
    let mut pdf = Vec::new();
    fs::File::open(file)
        .map_err(failed)?
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut pdf)
        .map_err(failed)?;
    if pdf.len() > max_bytes {
        return Err("The resulting PDF is too large to preview.".into());
    }
    Ok(pdf)
}
