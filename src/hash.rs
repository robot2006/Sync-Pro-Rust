//! Hashelés — a Python `fast_hash()` byte-pontos megfelelője.
//!
//! Python:
//! ```python
//! h = hashlib.blake2b(digest_size=32)
//! if partial and size > 512*1024*2:
//!     h.update(f.read(512*1024))           # első 512KB
//!     f.seek(-512*1024, 2); h.update(f.read(512*1024))  # utolsó 512KB
//!     h.update(size.to_bytes(8, 'little'))
//! else:
//!     h.update(chunk)  # 1MB chunkok, teljes fájl
//! ```
//!
//! A `Blake2b256` (32 byte) pontosan megegyezik a `digest_size=32`-vel.
//! A hex kimenet 64 karakter, kisbetűs.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use blake2::digest::{Update, VariableOutput};
use blake2::Blake2bVar;

const CHUNK: usize = 1 << 20; // 1 MB
const PARTIAL_BYTES: u64 = 512 * 1024; // 512 KB

/// Új 32-bájtos blake2b kontextus — megegyezik a Python
/// `hashlib.blake2b(digest_size=32)`-vel.
fn new_hasher() -> Blake2bVar {
    Blake2bVar::new(32).expect("blake2b digest_size=32")
}

/// `fast_hash(path, partial)`. Hibánál (megnyitás/olvasás) `None`-t ad,
/// pontosan mint a Python try/except: return None.
#[allow(dead_code)]
pub fn fast_hash(path: &Path, partial: bool) -> Option<String> {
    let counter = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    fast_hash_progress(path, partial, &counter, &stop)
}

/// `fast_hash(path, partial)` + közben növeli a megosztott `bytes_done`
/// számlálót a ténylegesen beolvasott bájtokkal — így a worker élő,
/// bájt-alapú progress-t tud mutatni (főleg nagy fájlok teljes hashénél).
/// `stop` igazra állításakor megszakad és `None`-t ad (LEÁLLÍTÁS gyors).
pub fn fast_hash_progress(
    path: &Path,
    partial: bool,
    bytes_done: &AtomicU64,
    stop: &AtomicBool,
) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = std::fs::metadata(path).ok()?.len();
    let mut h = new_hasher();

    let res: Option<()> = (|| {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        if partial && size > PARTIAL_BYTES * 2 {
            // Első 512KB.
            let mut buf = vec![0u8; PARTIAL_BYTES as usize];
            f.read_exact(&mut buf).ok()?;
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            h.update(&buf);
            bytes_done.fetch_add(PARTIAL_BYTES, Ordering::Relaxed);
            // Utolsó 512KB.
            f.seek(SeekFrom::End(-(PARTIAL_BYTES as i64))).ok()?;
            f.read_exact(&mut buf).ok()?;
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            h.update(&buf);
            bytes_done.fetch_add(PARTIAL_BYTES, Ordering::Relaxed);
            // Méret 8 byte little-endian — így elkerüljük a téves egyezést
            // két eltérő méretű fájl között, aminek megegyezik a feje/része.
            h.update(&size.to_le_bytes());
        } else {
            // Teljes fájl 1MB chunkokban, chunk-onként stop-csekk.
            let mut buf = vec![0u8; CHUNK];
            loop {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                let n = f.read(&mut buf).ok()?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
                bytes_done.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
        Some(())
    })();

    if res.is_none() {
        return None;
    }

    let mut out = vec![0u8; 32];
    h.finalize_variable(&mut out).expect("finalize");
    Some(hex::encode(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_hash_stable() {
        let tmp = std::env::temp_dir().join(format!(
            "syncpro_hash_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&tmp, b"hello world").unwrap();
        let h1 = fast_hash(&tmp, false);
        let h2 = fast_hash(&tmp, false);
        std::fs::remove_file(&tmp).ok();
        assert_eq!(h1, h2);
        assert_eq!(h1.unwrap().len(), 64);
    }

    #[test]
    fn partial_matches_full_for_small_file() {
        // Kis fájlnál a partial ugyanaz, mint a teljes (mert size <= 512KB*2).
        let tmp = std::env::temp_dir().join(format!(
            "syncpro_hash_small_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&tmp, b"hello world").unwrap();
        let full = fast_hash(&tmp, false);
        let partial = fast_hash(&tmp, true);
        std::fs::remove_file(&tmp).ok();
        assert_eq!(full, partial);
    }

    #[test]
    fn stop_aborts_hash() {
        let tmp = std::env::temp_dir().join(format!(
            "syncpro_hash_stop_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&tmp, b"hello world").unwrap();
        let counter = AtomicU64::new(0);
        let stop = AtomicBool::new(true);
        let r = fast_hash_progress(&tmp, false, &counter, &stop);
        std::fs::remove_file(&tmp).ok();
        assert!(r.is_none());
    }
}
