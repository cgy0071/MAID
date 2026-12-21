//! Document policy shared by the Markdown browser and chat links.
use anyhow::{ensure, Context, Result};
use std::{fs::File, io::Read, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Markdown,
    Source,
}

impl Format {
    pub(super) fn extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "txt" | "rs" | "py" | "toml" | "json" | "yaml" | "yml" | "csv" | "log"
            | "c" | "cpp" | "h" | "v" | "sv" | "js" | "ts" | "html" | "css" | "xml"
            | "sql" | "ps1" | "sh" => Some(Self::Source),
            _ => None,
        }
    }

    pub(super) fn path(path: &Path) -> Option<Self> {
        Self::extension(path.extension()?.to_str()?)
    }

    pub(super) fn preview(self) -> bool {
        self == Self::Markdown
    }
}

pub(super) fn read(root: &Path, path: &Path) -> Result<(Format, String)> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    let actual = path.canonicalize()?;
    ensure!(actual.starts_with(root), "Outside project");
    let format = Format::path(&actual).context("Unsupported document type")?;
    let file = File::open(actual)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.len() <= LIMIT, "Choose a text file up to 2 MiB");
    // Keep the bound even when an agent is appending to the file.
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT as usize, "Choose a text file up to 2 MiB");
    ensure!(!bytes.contains(&0), "Not a UTF-8 text document");
    Ok((format, String::from_utf8(bytes).context("Not a UTF-8 text document")?))
}
