//! Traverse by content. Member names never become filesystem paths.
use flate2::read::MultiGzDecoder;
use sevenz_rust2::{ArchiveReader, Password};
use std::io::{Cursor, Read};

pub const FILE: usize = 128 << 20;
pub const ENTRIES: usize = 4096;
const TOTAL: usize = 512 << 20;
type Outcome = Result<(), String>;
type Visitor<'a> = dyn FnMut(&[u8]) -> Outcome + 'a;

pub fn visit(data: &[u8], callback: &mut Visitor<'_>) -> Outcome {
    if data.len() > FILE {
        return Err("limit".into());
    }
    Budget {
        left: TOTAL,
        entries: ENTRIES,
    }
    .walk(data, 0, callback)
}

struct Budget {
    left: usize,
    entries: usize,
}
impl Budget {
    fn member(
        &mut self,
        reader: impl Read,
        size: Option<u64>,
        depth: u8,
        callback: &mut Visitor<'_>,
    ) -> Outcome {
        if depth >= 4 {
            return Err("limit".into());
        }
        let limit = self.left.min(if size.is_none() { TOTAL } else { FILE });
        if size.is_some_and(|n| n > limit as u64) {
            return Err("limit".into());
        }
        let mut buf = Vec::new();
        // Take ownership so stream decoders are dropped before descending.
        reader
            .take(limit as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "archive")?;
        if buf.len() > limit {
            return Err("limit".into());
        }
        if size.is_some_and(|n| n != buf.len() as u64) {
            return Err("truncated".into());
        }
        self.left -= buf.len();
        self.walk(&buf, depth + 1, callback)
    }
    fn count(&mut self, n: usize) -> Outcome {
        self.entries = self.entries.checked_sub(n).ok_or("limit")?;
        Ok(())
    }
    fn walk(&mut self, b: &[u8], depth: u8, cb: &mut Visitor<'_>) -> Outcome {
        if depth > 4 {
            return Err("limit".into());
        }
        if b.get(128..132) == Some(b"DICM") {
            if b.len() > FILE {
                return Err("limit".into());
            }
            return cb(b);
        }
        if b.starts_with(b"PK\x03\x04") || b.starts_with(b"PK\x05\x06") {
            let mut zip = zip::ZipArchive::new(Cursor::new(b)).map_err(|_| "zip")?;
            self.count(zip.len())?;
            for i in 0..zip.len() {
                let f = zip.by_index(i).map_err(|_| "zip")?;
                if !f.is_file() || f.name().starts_with("__MACOSX/") {
                    continue;
                }
                let n = f.size();
                self.member(f, Some(n), depth, cb)?;
            }
        } else if b.starts_with(b"7z\xbc\xaf\x27\x1c") {
            let mut a =
                ArchiveReader::new_with_memory_limit(Cursor::new(b), Password::empty(), 128 * 1024)
                    .map_err(|_| "7z")?;
            a.set_thread_count(1);
            self.count(a.archive().files.len())?;
            let mut result = Ok(());
            a.for_each_entries(|entry, r| {
                if result.is_ok() && !entry.is_directory() {
                    result = self.member(r, Some(entry.size()), depth, cb);
                }
                Ok(result.is_ok())
            })
            .map_err(|_| "7z")?;
            result?;
        } else if b.starts_with(b"BZh") {
            self.member(bzip2::read::MultiBzDecoder::new(b), None, depth, cb)?;
        } else if b.starts_with(b"\xfd7zXZ\0") {
            self.member(
                lzma_rust2::XzReader::new_mem_limit(b, true, 128 * 1024),
                None,
                depth,
                cb,
            )?;
        } else if b.starts_with(&[31, 139]) {
            self.member(MultiGzDecoder::new(b), None, depth, cb)?;
        } else if b.get(257..262) == Some(b"ustar") {
            let mut tar = tar::Archive::new(b);
            for f in tar.entries().map_err(|_| "tar")? {
                self.count(1)?;
                let f = f.map_err(|_| "tar")?;
                if !f.header().entry_type().is_file() {
                    continue;
                }
                let n = f.size();
                self.member(f, Some(n), depth, cb)?;
            }
        } else {
            if b.len() > FILE {
                return Err("limit".into());
            }
            return cb(b);
        }
        Ok(())
    }
}
