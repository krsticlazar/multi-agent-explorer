use std::{
    fs::{self, File, Metadata},
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::Path,
};

pub fn entry_metadata(path: &Path) -> Option<Metadata> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if metadata.file_type().is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points can redirect an otherwise normal path.
        if metadata.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    Some(metadata)
}

pub fn file_metadata(root: &Path, path: &Path) -> Option<Metadata> {
    let relative = path.strip_prefix(root).ok()?;
    let mut components = relative.components().peekable();
    let mut checked = root.to_path_buf();
    // The store root itself may be a link; only entries below it must not be.
    if !fs::metadata(&checked).ok()?.is_dir() {
        return None;
    }
    while let Some(std::path::Component::Normal(component)) = components.next() {
        checked.push(component);
        let metadata = entry_metadata(&checked)?;
        if components.peek().is_none() {
            return metadata.is_file().then_some(metadata);
        }
        if !metadata.is_dir() {
            return None;
        }
    }
    None
}

// The caller checks store ancestry before opening a file for tailing.
pub fn tail_lines(
    path: &Path,
    offset: &mut u64,
    mut feed: impl FnMut(&str) -> bool,
) -> io::Result<()> {
    let mut reader = BufReader::new(File::open(path)?);
    reader.seek(SeekFrom::Start(*offset))?;
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Ok(());
        }
        *offset += read as u64;
        if !feed(
            std::str::from_utf8(&line)
                .unwrap_or_default()
                .trim_end_matches(['\r', '\n']),
        ) {
            return Ok(());
        }
    }
}
