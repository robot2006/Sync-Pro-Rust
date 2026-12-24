//! Mappa bejárás — megfelel a Python `scan()` függvénynek.
//! Visszaad: Vec<(rel_path, abs_path, size)>.
//! Rejtett ('.'-el kezdődő VAGY Windows hidden/system) mappákat és fájlokat kihagyja.

use std::path::{Path, PathBuf};

use crate::fsutil;

#[derive(Clone)]
pub struct Entry {
    pub rel: String,
    pub abs: PathBuf,
    pub size: u64,
}

/// A Python `os.path.relpath` megfelelője: a `base`-hez viszonyított út,
/// OS-specifikus elválasztóval. Szétszedjük és újra összerakjuk,
/// hogy a Windows `\` elválasztót kapjunk (Python is azt adta).
fn relpath(abs: &Path, base: &Path) -> String {
    match abs.strip_prefix(base) {
        Ok(rel) => rel.to_string_lossy().replace('/', "\\"),
        // Ha nem prefix, visszaessünk a teljes útra.
        Err(_) => abs.to_string_lossy().into_owned(),
    }
}

/// Rekurzív vagy egy-szint bejárás. Hibákat (jogosultság, hiányzó fájl)
/// csendben átugorjuk — pontosan mint a Python try/except OSError.
/// Az eredmény determinisztikus sorrendbe rendezve (rel alapján), hogy a
/// UI és a tesztek stabilak legyenek.
pub fn scan(folder: &Path, recursive: bool) -> Vec<Entry> {
    let mut files = Vec::new();
    if recursive {
        walk_recursive(folder, folder, &mut files);
    } else {
        // Csak a legfelső szint, nem rejtett fájlok.
        if let Ok(it) = std::fs::read_dir(folder) {
            for e in it.flatten() {
                let p = e.path();
                if fsutil::is_hidden(&p) {
                    continue;
                }
                // Csak igazi fájlokat veszünk (symlink nélkül, mint a Python
                // is_file(follow_symlinks=False)). Szimbolikus link mappákat nem
                // követünk.
                let ft = match e.file_type() {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                if !ft.is_file() {
                    continue;
                }
                if let Ok(meta) = e.metadata() {
                    files.push(Entry {
                        rel: p
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        abs: p,
                        size: meta.len(),
                    });
                }
            }
        }
    }
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    files
}

fn walk_recursive(folder: &Path, base: &Path, out: &mut Vec<Entry>) {
    // A Python os.walk dirs[:] módosítással kihagyja a '.' mappákat,
    // és nem követi őket. Itt is csak a nem-rejtett almappákba megyünk be.
    let entries = match std::fs::read_dir(folder) {
        Ok(it) => it,
        Err(_) => return,
    };

    // Először a fájlokat gyűjtjük, közben a nem-rejtett almappákat is
    // bejárjuk rekurzívan (ugyanaz a sorrend nem garantált, de a tartalom azonos).
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for e in entries {
        let e = match e {
            Ok(e) => e,
            Err(_) => continue,
        };
        let p = e.path();
        if fsutil::is_hidden(&p) {
            continue;
        }
        let ft = match e.file_type() {
            Ok(t) => t,
            Err(_) => continue,
        };
        if ft.is_dir() {
            // Nem követjük a symlink-mappákat (os.walk alapból nem követ
            // symlinkeket topdown=True, followlinks=False esetén).
            subdirs.push(p);
        } else if ft.is_file() {
            if let Ok(meta) = e.metadata() {
                out.push(Entry {
                    rel: relpath(&p, base),
                    abs: p,
                    size: meta.len(),
                });
            }
        }
    }

    subdirs.sort();
    for d in subdirs {
        walk_recursive(&d, base, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn scan_recursive_skips_hidden() {
        let tmp = std::env::temp_dir().join(format!(
            "syncpro_scan_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(tmp.join("sub")).unwrap();
        fs::create_dir_all(tmp.join(".git")).unwrap();
        fs::write(tmp.join("a.txt"), b"hello").unwrap();
        fs::write(tmp.join(".hidden.txt"), b"x").unwrap();
        fs::write(tmp.join("sub").join("b.txt"), b"world").unwrap();
        fs::write(tmp.join(".git").join("c.txt"), b"nope").unwrap();

        let res = scan(&tmp, true);
        let names: Vec<&str> = res.iter().map(|e| e.rel.as_str()).collect();
        assert!(names.contains(&"a.txt"));
        assert!(names.contains(&"sub\\b.txt") || names.contains(&"sub/b.txt"));
        assert!(!names.iter().any(|n| n.contains(".git") || n.starts_with('.')));
        assert!(!names.iter().any(|n| n.ends_with(".hidden.txt")));

        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn scan_non_recursive() {
        let tmp = std::env::temp_dir().join(format!(
            "syncpro_scan_nr_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(tmp.join("sub")).unwrap();
        fs::write(tmp.join("a.txt"), b"hello").unwrap();
        fs::write(tmp.join("sub").join("b.txt"), b"world").unwrap();

        let res = scan(&tmp, false);
        let names: Vec<&str> = res.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(names, vec!["a.txt"]);
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn scan_sorted() {
        let tmp = std::env::temp_dir().join(format!(
            "syncpro_scan_sort_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("z.txt"), b"1").unwrap();
        fs::write(tmp.join("a.txt"), b"2").unwrap();
        let res = scan(&tmp, false);
        let names: Vec<&str> = res.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(names, vec!["a.txt", "z.txt"]);
        fs::remove_dir_all(&tmp).ok();
    }
}
