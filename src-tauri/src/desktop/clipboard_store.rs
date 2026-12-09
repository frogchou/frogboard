use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

const LIMIT: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Image,
}

impl Kind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Text => "txt",
            Self::Image => "png",
        }
    }
}

#[derive(Debug)]
pub(super) struct Entry {
    pub id: u64,
    pub recorded_at: u64,
    pub kind: Kind,
    path: PathBuf,
}

impl Entry {
    pub fn preview(&self) -> io::Result<String> {
        if self.kind == Kind::Image {
            return Ok(String::new());
        }
        let mut bytes = Vec::new();
        File::open(&self.path)?.take(640).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).chars().take(160).collect())
    }

    pub fn read(&self) -> io::Result<Vec<u8>> {
        fs::read(&self.path)
    }
}

// One file per record. Only atomically renamed files are visible to readers.
pub(super) fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    let files = match fs::read_dir(dir) {
        Ok(files) => files,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut rows = Vec::new();
    for file in files {
        let file = file?;
        if !file.file_type()?.is_file() {
            continue;
        }
        let path = file.path();
        let kind = match path.extension().and_then(|ext| ext.to_str()) {
            Some("txt") => Kind::Text,
            Some("png") => Kind::Image,
            _ => continue,
        };
        let Some((id, recorded_at)) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.split_once('-'))
            .and_then(|(id, at)| Some((id.parse().ok()?, at.parse().ok()?)))
        else {
            continue;
        };
        rows.push(Entry {
            id,
            recorded_at,
            kind,
            path,
        });
    }
    rows.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.id));
    Ok(rows)
}

pub(super) fn append(dir: &Path, kind: Kind, at: u64, data: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let rows = list(dir)?;
    let id = rows.first().map_or(at, |entry| at.max(entry.id + 1));
    let temporary = dir.join("pending.tmp");
    fs::write(&temporary, data)?;
    fs::rename(temporary, dir.join(format!("{id}-{at}.{}", kind.suffix())))?;
    for expired in rows.into_iter().skip(LIMIT - 1) {
        fs::remove_file(expired.path)?;
    }
    Ok(())
}

pub(super) fn recent(dir: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = list(dir)?;
    entries.truncate(LIMIT);
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_only_latest_sixty_mixed_records_even_when_clock_moves_back() {
        let dir = std::env::temp_dir().join(format!("frog-clipboard-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(recent(&dir).unwrap().is_empty());
        for n in 0..65 {
            let kind = if n % 2 == 0 { Kind::Image } else { Kind::Text };
            append(&dir, kind, 100 - n, &[n as u8]).unwrap();
        }
        fs::write(dir.join("pending.tmp"), b"incomplete").unwrap();
        let rows = list(&dir).unwrap();
        assert_eq!(rows.len(), 60);
        assert_eq!(rows[0].kind, Kind::Image);
        assert_eq!(rows[0].recorded_at, 36);
        assert_eq!(rows[0].read().unwrap(), [64]);
        assert_eq!(rows[59].read().unwrap(), [5]);
        assert_eq!(rows[0].preview().unwrap(), "");
        append(&dir, Kind::Text, 37, "蛙".repeat(240).as_bytes()).unwrap();
        let row = recent(&dir).unwrap().remove(0);
        assert_eq!(row.preview().unwrap(), "蛙".repeat(160));
        assert_eq!(row.read().unwrap(), "蛙".repeat(240).as_bytes());
        fs::remove_dir_all(dir).unwrap();
    }
}
