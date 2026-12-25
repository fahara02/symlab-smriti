//! Files of JSON lines, appended and flushed one line at a time, rewritten whole through a
//! temporary file and a rename. A line cut by a crash at the end is left out when read.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// A file of lines open for appending.
#[derive(Debug)]
pub struct LinesFile {
    path: PathBuf,
    file: File,
    lines: usize,
}

impl LinesFile {
    /// Opens (or makes) the file and returns it with its whole lines.
    pub fn open(path: &Path) -> io::Result<(LinesFile, Vec<String>)> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let lines: Vec<String> = text
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
            .map(|line| line.trim_end().to_owned())
            .filter(|line| !line.is_empty())
            .collect();
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let opened = LinesFile {
            path: path.to_path_buf(),
            file,
            lines: lines.len(),
        };
        Ok((opened, lines))
    }

    /// Appends one line and flushes it to the disk.
    pub fn append(&mut self, line: &str) -> io::Result<()> {
        let mut bytes = Vec::with_capacity(line.len().saturating_add(1));
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        self.file.write_all(&bytes)?;
        self.file.sync_data()?;
        self.lines = self.lines.saturating_add(1);
        Ok(())
    }

    /// Lines in the file.
    pub fn lines(&self) -> usize {
        self.lines
    }

    /// Replaces the whole file with `lines`.
    pub fn rewrite(&mut self, lines: &[String]) -> io::Result<()> {
        write_whole(&self.path, &lines.join("\n"))?;
        self.file = OpenOptions::new().append(true).open(&self.path)?;
        self.lines = lines.len();
        Ok(())
    }
}

/// Writes `text` (and a final line end) to `path` through a temporary file and a rename.
pub fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let temporary = PathBuf::from(temporary);
    let mut file = File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    if !text.is_empty() {
        file.write_all(b"\n")?;
    }
    file.sync_all()?;
    fs::rename(&temporary, path)
}

/// The text of `path`, or none when it does not exist.
pub fn read_whole(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
