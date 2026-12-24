//! Fájl/mappa segédfüggvények — a Python `shutil`, `os` hívások megfelelői.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Teljes rejtett-vizsgálat: név + Windows attribútum (0x2=HIDDEN, 0x4=SYSTEM).
/// Nem-Windows-on csak a név számít.
pub fn is_hidden(path: &Path) -> bool {
    if let Some(name) = path.file_name().map(|n| n.to_string_lossy()) {
        if name.starts_with('.') {
            return true;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let attrs = meta.file_attributes();
            const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
            const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
            if attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
                return true;
            }
        }
    }
    false
}

/// `shutil.copy2`: tartalom + metadata (mtime). Atomi: tmp fájlba írunk,
/// majd átnevezzük, így félbemaradt másolás nem hagy félig kész célt.
/// Readonly forrást/célt is kezel: a célról másolás előtt levesszük a
/// readonly bitet, a végén pedig visszaállítjuk a forrás permission-jeit.
#[allow(dead_code)]
pub fn copy2(src: &Path, dst: &Path) -> std::io::Result<u64> {
    let counter = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    copy2_progress(src, dst, &counter, &stop)
}

/// `copy2` + élő bájt-számláló + megszakíthatóság.
/// `stop` igazra állításakor `Interrupted` hibával tér vissza és a tmp-t törli.
pub fn copy2_progress(
    src: &Path,
    dst: &Path,
    bytes_done: &AtomicU64,
    stop: &AtomicBool,
) -> std::io::Result<u64> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Ha a cél létezik és readonly, levesszük a bitet, különben File::create elhasal.
    if dst.exists() {
        let _ = clear_readonly(dst);
    }
    // Forrás metadata előre (méret ellenőrzéshez + mtime + readonly másoláshoz).
    let src_meta = std::fs::metadata(src)?;
    let src_len = src_meta.len();
    let src_readonly = src_meta.permissions().readonly();

    let mut src_f = std::fs::File::open(src)?;

    // Tmp fájl a cél mellé (azonos filesystem → rename atomi).
    let tmp = tmp_sibling(dst);
    let mut dst_f = std::fs::File::create(&tmp)?;

    const COPY_CHUNK: usize = 1 << 20; // 1 MB
    let mut buf = vec![0u8; COPY_CHUNK];
    let mut total: u64 = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            drop(dst_f);
            let _ = std::fs::remove_file(&tmp);
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "másolás megszakítva",
            ));
        }
        let n = src_f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst_f.write_all(&buf[..n])?;
        total += n as u64;
        bytes_done.fetch_add(n as u64, Ordering::Relaxed);
    }
    dst_f.flush()?;
    drop(dst_f);

    // Méret-ellenőrzés: csonka másolást ne rename-eljünk át.
    if total != src_len {
        let _ = std::fs::remove_file(&tmp);
        return Err(std::io::Error::other(format!(
            "méreteltérés másoláskor: várt {src_len}, írva {total}"
        )));
    }

    // mtime (és atime) átmásolása a forrásról a tmp-re.
    let mtime = filetime::FileTime::from_last_modification_time(&src_meta);
    let atime = filetime::FileTime::from_last_access_time(&src_meta);
    let _ = filetime::set_file_times(&tmp, atime, mtime);

    // Atomi csere: ha a cél létezett, előbb töröljük (Windows rename nem ír felül).
    if dst.exists() {
        let _ = clear_readonly(dst);
        let _ = std::fs::remove_file(dst);
    }
    match std::fs::rename(&tmp, dst) {
        Ok(_) => {}
        Err(e) => {
            // Fallback: copy + tmp törlés (pl. eltérő kötet — bár tmp sibling, ritka).
            let _ = std::fs::copy(&tmp, dst);
            let _ = std::fs::remove_file(&tmp);
            // mtime újra a végső célra (copy nem őrzi).
            let _ = filetime::set_file_times(dst, atime, mtime);
            if !dst.exists() {
                return Err(e);
            }
        }
    }

    // Readonly (+ permission) másolása, mint a shutil.copy2.
    if src_readonly {
        if let Ok(meta) = std::fs::metadata(dst) {
            let mut perms = meta.permissions();
            perms.set_readonly(true);
            let _ = std::fs::set_permissions(dst, perms);
        }
    }
    Ok(total)
}

fn tmp_sibling(dst: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let mut tmp = dst.as_os_str().to_owned();
    tmp.push(format!(".syncpro-tmp-{pid}-{nanos}"));
    PathBuf::from(tmp)
}

/// `os.chmod(path, stat.S_IWRITE)` + törlés. Fájlra ÉS üres mappára is jó.
/// Nem-üres mappát nem töröl (arra `remove_dir_all_force` való).
pub fn remove_force(path: &Path) -> std::io::Result<()> {
    let _ = clear_readonly(path);
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir(path),
        _ => std::fs::remove_file(path),
    }
}

/// Bármit (fájl / nem-üres mappa) töröl readonly-bitek levétele után.
/// Előbb rekurzívan végigmegy és mindenhol levesszük a readonly-t,
/// hogy a `remove_dir_all` Windows-on ne hasaljon el.
pub fn remove_any_force(path: &Path) -> std::io::Result<()> {
    clear_readonly_recursive(path);
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if m.is_dir() && !m.file_type().is_symlink() {
            return std::fs::remove_dir_all(path);
        }
    }
    // trash fallback előtt: fájl vagy symlink
    match std::fs::remove_file(path) {
        Ok(_) => Ok(()),
        Err(_) => std::fs::remove_dir_all(path),
    }
}

fn clear_readonly_recursive(path: &Path) {
    // Legjobb szándék szerint; hibákat nyeljük (törlés úgyis jelez).
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if m.file_type().is_symlink() {
            return;
        }
        if m.is_dir() {
            if let Ok(it) = std::fs::read_dir(path) {
                for e in it.flatten() {
                    clear_readonly_recursive(&e.path());
                }
            }
        }
    }
    let _ = clear_readonly(path);
}

/// Levesszük a readonly attribútumot (Windows: read-only bit).
pub fn clear_readonly(path: &Path) -> std::io::Result<()> {
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_readonly(false);
    std::fs::set_permissions(path, perms)
}

/// Rekurzívan összegyűjti a (nem rejtett) ALMAPPA relatív útjait
/// a `base`-hez viszonyítva. A `base` maga nincs benne.
/// `recursive=false` esetén csak a legfelső szintet adja (fontos:
/// nem-rekurzív syncnél a tükrözés se nyúljon mélyebbre).
pub fn collect_dirs(base: &Path, recursive: bool) -> Vec<String> {
    let mut out = Vec::new();
    if recursive {
        collect_dirs_rec(base, base, &mut out);
    } else if let Ok(it) = std::fs::read_dir(base) {
        for e in it.flatten() {
            if is_hidden(&e.path()) {
                continue;
            }
            if let Ok(ft) = e.file_type() {
                if ft.is_dir() {
                    if let Ok(rel) = e.path().strip_prefix(base).map(|p| p.to_path_buf()) {
                        out.push(rel.to_string_lossy().replace('/', "\\"));
                    }
                }
            }
        }
    }
    out
}

fn collect_dirs_rec(folder: &Path, base: &Path, out: &mut Vec<String>) {
    let entries = match std::fs::read_dir(folder) {
        Ok(it) => it,
        Err(_) => return,
    };
    for e in entries {
        let e = match e {
            Ok(e) => e,
            Err(_) => continue,
        };
        let p = e.path();
        if is_hidden(&p) {
            continue;
        }
        let ft = match e.file_type() {
            Ok(t) => t,
            Err(_) => continue,
        };
        if ft.is_dir() {
            if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('/', "\\"));
            }
            collect_dirs_rec(&p, base, out);
        }
    }
}

/// Fájl létezésének ellenőrzése (gyors, mint az `os.path.exists`).
pub fn exists(path: &Path) -> bool {
    std::fs::metadata(path).is_ok()
}

/// `os.path.getsize` — hibára 0/None. Itt Option-öt adunk vissza.
pub fn getsize(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|m| m.len())
}

/// `os.path.getmtime` másodpercekben (f64), mint a Python.
pub fn getmtime(path: &Path) -> Option<f64> {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
}

/// `os.path.getctime` — Windows-on a creation time. Másodpercek (f64).
/// Linuxon a `created()` gyakran nem támogatott → ilyenkor mtime-ra esünk
/// vissza, hogy az "auto-delete legrégebbi marad" ott is működjön.
pub fn getctime(path: &Path) -> Option<f64> {
    let meta = std::fs::metadata(path).ok()?;
    if let Ok(t) = meta.created() {
        if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
            return Some(d.as_secs_f64());
        }
    }
    // Fallback: mtime (Linux / egzotikus FS).
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
}

/// Útvonal normalizálása — megfelel a Python `os.path.normpath`-jának
/// az "ugyanaz-e a forrás és cél" összehasonlításnál.
/// Windows-on case-insensitive összehasonlításhoz kisbetűsítünk.
pub fn normpath(p: &Path) -> PathBuf {
    // A canonicalize abszolút utat ad és feloldja a szimbolikus linkeket,
    // de megbukhat ha a fájl nem létezik. Visszaessünk a str normalizálásra.
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    let s = p.to_string_lossy().replace('/', "\\");
    let mut parts: Vec<&str> = Vec::new();
    for part in s.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    PathBuf::from(parts.join("\\"))
}

/// Case-insensitive (Windows) / sensitive (Unix) összehasonlítás arra,
/// hogy a forrás és cél ugyanaz-e.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let na = normpath(a);
    let nb = normpath(b);
    #[cfg(windows)]
    {
        na.to_string_lossy().to_lowercase() == nb.to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        na == nb
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy2_preserves_mtime() {
        let dir = std::env::temp_dir().join(format!(
            "syncpro_copy2_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.txt");
        std::fs::write(&src, b"abc").unwrap();
        let dst = dir.join("sub").join("dst.txt");
        copy2(&src, &dst).unwrap();

        let sm = std::fs::metadata(&src).unwrap().modified().unwrap();
        let dm = std::fs::metadata(&dst).unwrap().modified().unwrap();
        let diff = sm
            .duration_since(dm)
            .or_else(|_| dm.duration_since(sm))
            .unwrap()
            .as_secs();
        assert!(diff <= 1, "mtime should match within 1s");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn copy2_atomic_no_partial_on_stop() {
        let dir = std::env::temp_dir().join(format!(
            "syncpro_copy2stop_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.bin");
        std::fs::write(&src, vec![7u8; 3 << 20]).unwrap();
        let dst = dir.join("dst.bin");
        let counter = AtomicU64::new(0);
        let stop = AtomicBool::new(true); // azonnal stop
        let r = copy2_progress(&src, &dst, &counter, &stop);
        assert!(r.is_err());
        assert!(!dst.exists(), "megszakításkor nem maradhat félig kész cél");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remove_force_clears_readonly() {
        let dir = std::env::temp_dir().join(format!(
            "syncpro_rm_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("ro.txt");
        std::fs::write(&f, b"x").unwrap();
        let mut perms = std::fs::metadata(&f).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&f, perms).unwrap();

        remove_force(&f).unwrap();
        assert!(!exists(&f));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn collect_dirs_respects_recursive_flag() {
        let dir = std::env::temp_dir().join(format!(
            "syncpro_dirs_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("a").join("b")).unwrap();
        let flat = collect_dirs(&dir, false);
        let rec = collect_dirs(&dir, true);
        assert!(flat.contains(&"a".to_string()));
        assert!(!flat.iter().any(|d| d.contains("b")));
        assert!(rec.iter().any(|d| d.contains("b")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
