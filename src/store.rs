use std::{
    fs::{self, File, Metadata},
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::Path,
};

pub fn entry_metadata(path: &Path) -> Option<Metadata> {
    unlinked(fs::symlink_metadata(path).ok()?)
}

/// `None` for a link or another entry that can redirect a path.
pub fn unlinked(metadata: Metadata) -> Option<Metadata> {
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    created: Option<std::time::SystemTime>,
    modified: Option<std::time::SystemTime>,
}

impl Stamp {
    pub fn new(m: &Metadata) -> Self {
        Self {
            len: m.len(),
            created: m.created().ok(),
            modified: m.modified().ok(),
        }
    }
}

#[derive(Default)]
pub struct Continuity {
    pub stamp: Option<Stamp>,
    sample: u64,
}

impl Continuity {
    // On growth, compare both the identity-bearing header and the bytes
    // immediately preceding the old EOF. Keep no transcript text.
    pub fn check(&mut self, path: &Path, metadata: &Metadata) -> io::Result<bool> {
        let now = Stamp::new(metadata);
        if self.stamp == Some(now) && now.modified.is_some() {
            return Ok(false);
        }
        let mut file = File::open(path)?;
        let mut sample = |len: u64| -> io::Result<u64> {
            use std::hash::{DefaultHasher, Hasher};
            use std::io::Read;
            let mut hash = DefaultHasher::new();
            let mut bytes = [0; 4096];
            for start in [0, len.saturating_sub(4096)] {
                file.seek(SeekFrom::Start(start))?;
                let part = &mut bytes[..(len - start).min(4096) as usize];
                file.read_exact(part)?;
                hash.write(part);
            }
            Ok(hash.finish())
        };
        let replaced = if let Some(old) = self.stamp {
            now.created != old.created
                || now.len < old.len
                || (now.len == old.len && now.modified != old.modified)
                || sample(old.len)? != self.sample
        } else {
            false
        };
        self.sample = sample(now.len)?;
        self.stamp = Some(now);
        Ok(replaced)
    }
}

// Discard oversized records through the next newline. Keep an incomplete
// record uncommitted so no suffix can be mistaken for a separate event.
const LIMIT: usize = 8 * 1024 * 1024;
pub fn read_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<usize> {
    line.clear();
    let mut count = 0;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(count);
        }
        let end = buf.iter().position(|&b| b == b'\n');
        let n = end.map_or(buf.len(), |i| i + 1);
        count += n;
        if count <= LIMIT {
            line.extend_from_slice(&buf[..n]);
        } else {
            line.clear();
            if end.is_some() {
                line.push(b'\n');
            }
        }
        reader.consume(n);
        if end.is_some() {
            return Ok(count);
        }
    }
}

/// Codex compresses older session files to `.jsonl.zst`.
pub fn is_compressed(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "zst")
}

// The caller checks store ancestry before opening a file for tailing.
// Compressed files cannot be entered midway: they are read from the start on
// every call, `offset` stays 0, and the caller skips unchanged files.
pub fn tail_lines(path: &Path, offset: &mut u64, feed: impl FnMut(&str) -> bool) -> io::Result<()> {
    let mut file = File::open(path)?;
    if is_compressed(path) {
        let decoder = zstd::Decoder::new(file)?;
        return feed_lines(BufReader::new(decoder), &mut 0, feed);
    }
    file.seek(SeekFrom::Start(*offset))?;
    feed_lines(BufReader::new(file), offset, feed)
}

fn feed_lines(
    mut reader: impl BufRead,
    offset: &mut u64,
    mut feed: impl FnMut(&str) -> bool,
) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        let read = read_line(&mut reader, &mut line)?;
        if line.last() != Some(&b'\n') {
            return Ok(());
        }
        *offset += read as u64;
        if read > LIMIT {
            continue;
        }
        if !feed(
            std::str::from_utf8(&line)
                .unwrap_or_default()
                .trim_end_matches(['\r', '\n']),
        ) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn partial_and_oversized_records_recover_at_newlines() {
        let path = std::env::temp_dir().join(format!("max-large-{}", std::process::id()));
        fs::write(&path, vec![b'x'; 4 * 1024 * 1024]).unwrap();
        let mut offset = 0;
        tail_lines(&path, &mut offset, |_| panic!()).unwrap();
        assert_eq!(offset, 0);
        let mut file = File::options().append(true).open(&path).unwrap();
        file.write_all(b"\n").unwrap();
        file.write_all(&vec![b'y'; 8 * 1024 * 1024 + 1]).unwrap();
        file.write_all(b"\nnext\n").unwrap();
        drop(file);
        let mut sizes = Vec::new();
        tail_lines(&path, &mut offset, |line| {
            sizes.push(line.len());
            true
        })
        .unwrap();
        tail_lines(&path, &mut offset, |_| panic!()).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(sizes, [4 * 1024 * 1024, 4]);
    }
}
