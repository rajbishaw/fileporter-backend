//! BLAKE3 content hashing for duplicate detection. Callers never pass cloud
//! placeholders or symlinks: reading those would download or follow them.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Bytes read for the quick first-pass hash.
pub const PARTIAL: u64 = 64 * 1024;

/// Read buffer size. Large enough that BLAKE3's SIMD paths and the OS
/// read-ahead are used well; cancellation is checked once per buffer (about
/// a millisecond of reading on an SSD).
pub const BUF: usize = 1024 * 1024;

/// Hex BLAKE3 of empty input: the content hash of a zero-byte file, in the
/// same format as [`hash_file`], without opening the file.
pub fn empty_hash() -> String {
    blake3::Hasher::new().finalize().to_hex().to_string()
}

/// Hex BLAKE3 of the first `limit` bytes (or the whole file), calling
/// `on_bytes` with each chunk's length and stopping early if `cancelled`.
pub fn hash_file(
    path: &Path,
    limit: Option<u64>,
    cancelled: &dyn Fn() -> bool,
    on_bytes: &mut dyn FnMut(u64),
) -> io::Result<String> {
    let len = limit.map_or(BUF, |l| BUF.min(l.max(1) as usize));
    hash_file_buf(path, limit, &mut vec![0u8; len], cancelled, on_bytes)
}

/// [`hash_file`] reading through a caller's buffer, so a worker hashing many
/// files allocates it once. Any non-empty buffer gives the same hash.
pub fn hash_file_buf(
    path: &Path,
    limit: Option<u64>,
    buf: &mut [u8],
    cancelled: &dyn Fn() -> bool,
    on_bytes: &mut dyn FnMut(u64),
) -> io::Result<String> {
    assert!(!buf.is_empty());
    if cancelled() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    let mut f = File::open(path)?;
    let mut h = blake3::Hasher::new();
    let mut left = limit.unwrap_or(u64::MAX);
    while left > 0 {
        let want = buf.len().min(left.min(usize::MAX as u64) as usize);
        let n = match f.read(&mut buf[..want]) {
            Ok(n) => n,
            // A signal, not a cancel: retry (Interrupted means cancelled
            // to callers).
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        on_bytes(n as u64);
        left -= n as u64;
        if left > 0 && cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
    }
    Ok(h.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_and_full_hashes() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        let mut body = vec![1u8; 100_000];
        std::fs::write(&a, &body).unwrap();
        body[99_999] = 2; // differs after the first 64 KB
        std::fs::write(&b, &body).unwrap();
        let none = &|| false;
        let mut n = 0;
        let pa = hash_file(&a, Some(PARTIAL), none, &mut |b| n += b).unwrap();
        assert_eq!(n, PARTIAL);
        assert_eq!(pa, hash_file(&b, Some(PARTIAL), none, &mut |_| {}).unwrap());
        assert_ne!(
            hash_file(&a, None, none, &mut |_| {}).unwrap(),
            hash_file(&b, None, none, &mut |_| {}).unwrap()
        );
        assert_eq!(
            hash_file(&a, None, none, &mut |_| {}).unwrap(),
            blake3::hash(&std::fs::read(&a).unwrap())
                .to_hex()
                .to_string()
        );
        assert!(hash_file(&a, None, &|| true, &mut |_| {}).is_err());
    }

    #[test]
    fn empty_hash_matches_an_empty_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("empty");
        std::fs::write(&p, b"").unwrap();
        let none = &|| false;
        assert_eq!(
            empty_hash(),
            hash_file(&p, None, none, &mut |_| {}).unwrap()
        );
        assert_eq!(
            empty_hash(),
            hash_file(&p, Some(PARTIAL), none, &mut |_| {}).unwrap()
        );
    }

    #[test]
    fn buffer_size_does_not_change_the_hash() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        let body: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(&p, &body).unwrap();
        let none = &|| false;
        let want = blake3::hash(&body).to_hex().to_string();
        for len in [1, 4096, 65_536, BUF, 4 * BUF] {
            let mut n = 0;
            let got = hash_file_buf(&p, None, &mut vec![0; len], none, &mut |b| n += b);
            assert_eq!(got.unwrap(), want, "buffer {len}");
            assert_eq!(n, body.len() as u64);
        }
        let partial = blake3::hash(&body[..PARTIAL as usize]).to_hex().to_string();
        let got = hash_file_buf(&p, Some(PARTIAL), &mut vec![0; BUF], none, &mut |_| {});
        assert_eq!(got.unwrap(), partial);
        // Cancelled part-way through a large file.
        let calls = std::cell::Cell::new(0);
        let cancel = || {
            calls.set(calls.get() + 1);
            calls.get() > 2
        };
        let err = hash_file_buf(&p, None, &mut vec![0; 65_536], &cancel, &mut |_| {});
        assert_eq!(err.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
    }
}
