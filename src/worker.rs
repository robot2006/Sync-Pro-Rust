//! Worker logika — a Python `SyncPro.run()` teljes ágát implementálja:
//! compare / sync / duplikátum módok, átnevezés-detektálás, mappatükrözés.
//!
//! A futtatás külön szálon történik; a UI-val `UiEvent` csatornán kommunikál.
//! A leállítást egy megosztott `AtomicBool` jelzi (`stop_event`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use rayon::prelude::*;

use crate::events::{LogTag, ResultRow, UiEvent};
use crate::fsutil;
use crate::hash::fast_hash_progress;
use crate::i18n::Lang;
use crate::rename::build_rename_map;
use crate::scan::{scan, Entry};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Compare,
    Sync,
    Dup,
}

#[allow(dead_code)]
impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Compare => "compare",
            Mode::Sync => "sync",
            Mode::Dup => "dup",
        }
    }
}

pub struct RunParams {
    pub source: PathBuf,
    pub target: Option<PathBuf>,
    pub mode: Mode,
    pub recursive: bool,
    pub strict: bool,
    pub rename_detect: bool,
    pub lang: Lang,
}

#[allow(dead_code)]
impl RunParams {
    /// Későbbi worker-oldali lokalizációhoz megőrizve (most az app fordít).
    pub fn language(&self) -> Lang {
        self.lang
    }
}

/// A futtatás kontextusa: csatorna a UI felé, megosztott stop flag.
pub struct Worker {
    pub tx: Sender<UiEvent>,
    pub stop: std::sync::Arc<AtomicBool>,
}

/// Ekkora (vagy nagyobb) fájl másolásánál már élő, bájt-alapú progress-t
/// mutatunk. Kisebb fájloknál felesleges szálat indítani.
const LARGE_FILE_THRESHOLD: u64 = 16 * 1024 * 1024; // 16 MB

/// Bájt-alapú progress riporter: külön szálon ~200ms-ként leolvassa a
/// megosztott `AtomicU64` számlálót, kiszámolja a sebességet + ETA-t, és
/// `ProgressBytes` eseményt küld a UI-nak. `stop_and_join()`-nal áll le.
struct ByteReporter {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl ByteReporter {
    fn stop_and_join(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Worker {
    #[inline]
    fn log(&self, text: &str, tag: LogTag) {
        let _ = self.tx.send(UiEvent::Log {
            text: text.to_string(),
            tag,
        });
    }

    #[inline]
    fn progress(&self, current: usize, total: usize, phase: &str) {
        let _ = self.tx.send(UiEvent::Progress {
            current,
            total,
            phase: phase.to_string(),
        });
    }

    /// Elindít egy `ByteReporter` szálat, amely ~200ms-ként bájt-alapú
    /// progress eseményt küld (sebességgel + ETA-val) a megadott fázisról.
    fn spawn_byte_reporter(
        &self,
        bytes_done: Arc<AtomicU64>,
        bytes_total: u64,
        phase: &str,
        file: Option<String>,
    ) -> ByteReporter {
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let tx = self.tx.clone();
        let phase = phase.to_string();
        let handle = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut last_bytes: u64 = 0;
            let mut last_time = start;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if stop2.load(Ordering::Relaxed) {
                    break;
                }
                let cur = bytes_done.load(Ordering::Relaxed);
                let now = std::time::Instant::now();
                let dt = now.duration_since(last_time).as_secs_f64();
                let speed = if dt > 0.0 && cur >= last_bytes {
                    (cur - last_bytes) as f64 / dt
                } else {
                    0.0
                };
                let remaining = bytes_total.saturating_sub(cur);
                let eta = if speed > 1.0 {
                    Some(remaining as f64 / speed)
                } else {
                    None
                };
                let _ = tx.send(UiEvent::ProgressBytes {
                    bytes_done: cur,
                    bytes_total,
                    phase: phase.clone(),
                    file: file.clone(),
                    speed_bps: speed.round() as u64,
                    eta_secs: eta,
                });
                last_bytes = cur;
                last_time = now;
            }
            // Záró jelentés: az utolsó tényleges érték (sebesség nélkül).
            let cur = bytes_done.load(Ordering::Relaxed);
            let _ = tx.send(UiEvent::ProgressBytes {
                bytes_done: cur,
                bytes_total,
                phase,
                file,
                speed_bps: 0,
                eta_secs: None,
            });
        });
        ByteReporter {
            stop,
            handle: Some(handle),
        }
    }

    #[inline]
    fn add_result(&self, row: ResultRow) {
        let _ = self.tx.send(UiEvent::AddResult(row));
    }

    #[inline]
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Maximális szálak száma: min((cpu*2), 16) — mint a Python.
    fn max_workers() -> usize {
        let cpu = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        (cpu * 2).min(16)
    }

    /// Rayon globál pool limitálása (egyszeri; ha már initelve van, ignoráljuk).
    fn ensure_thread_pool() {
        let n = Self::max_workers();
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global();
    }

    /// Fő belépési pont — megfelel a Python `run()`-nak.
    pub fn run(&self, params: RunParams) {
        Self::ensure_thread_pool();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.run_inner(params);
        }));
        if let Err(payload) = result {
            // Megfelel a Python `except Exception: write_error_log(traceback...)`.
            let msg = panic_message(&payload);
            crate::write_error_log(&format!("Worker panic: {msg}"));
            self.log(&format!("[KRITIKUS HIBA] {msg}"), LogTag::Error);
        }

        // finally blokk: gomb állapotok, státusz.
        let _ = self.tx.send(UiEvent::RunFinished);
        if self.stopped() {
            let _ = self.tx.send(UiEvent::Status("STOPPED".to_string()));
            self.log("[RENDSZER] Szál leállítva.", LogTag::Warning);
        } else {
            let _ = self.tx.send(UiEvent::ProgressDone);
            let _ = self.tx.send(UiEvent::Status("DONE".to_string()));
            let _ = self.tx.send(UiEvent::DoneInfo("DONE".to_string()));
        }
    }

    fn run_inner(&self, p: RunParams) {
        self.log("Fájllista felépítése...", LogTag::Info);
        let src_entries = scan(&p.source, p.recursive);
        let tgt_entries = if p.mode == Mode::Dup {
            Vec::new()
        } else if let Some(t) = p.target.as_ref() {
            scan(t, p.recursive)
        } else {
            Vec::new()
        };
        if self.stopped() {
            return;
        }

        match p.mode {
            Mode::Dup => self.run_dup(&src_entries),
            _ => self.run_compare_sync(p, &src_entries, &tgt_entries),
        }
    }

    // ----------------------------------------------------------------
    //  DUPLIKÁTUM KERESÉS
    // ----------------------------------------------------------------
    fn run_dup(&self, src_entries: &[Entry]) {
        // Méret szerinti csoportosítás; a Python:
        //   candidates = [f for files in size_map.values() if len(files) > 1 ...]
        let mut size_map: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        for e in src_entries {
            size_map.entry(e.size).or_default().push(e.abs.clone());
        }
        // (path, size) párok, hogy a bájt-alapú progress összes méretét ismerjük.
        let mut candidates: Vec<(PathBuf, u64)> = Vec::new();
        for (size, paths) in &size_map {
            if paths.len() > 1 {
                for p in paths {
                    candidates.push((p.clone(), *size));
                }
            }
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0));
        let total = candidates.len();
        let bytes_total: u64 = candidates.iter().map(|(_, s)| s).sum();

        self.log(
            &format!(
                "[START] {} fájlból {} lehetséges duplikátum (méret alapján)...",
                src_entries.len(),
                total
            ),
            LogTag::Info,
        );

        // Párhuzamos hash. Rayon map() teljesen szálbiztos: minden szál a
        // saját kimenetét építi, majd a collect() a fő szálon fűzi össze.
        // Megszakítás: a closure elején + hash-en belül chunk-onként csekkoljuk
        // a stop flaget, így a LEÁLLÍTÁS nagy fájloknál is gyorsan hat.
        // A megosztott bájt-számláló miatt a ByteReporter élő progress-t ad.
        let stop = self.stop.clone();
        let bytes_done = Arc::new(AtomicU64::new(0));
        let reporter =
            self.spawn_byte_reporter(bytes_done.clone(), bytes_total, "Hashelés", None);
        let hashed: Vec<(PathBuf, Option<String>)> = candidates
            .par_iter()
            .map(|(p, _)| {
                if stop.load(Ordering::Relaxed) {
                    return (p.clone(), None);
                }
                (
                    p.clone(),
                    fast_hash_progress(p, true, &bytes_done, &stop),
                )
            })
            .collect();
        reporter.stop_and_join();

        // Besorolás hash -> [paths], progress közben.
        let mut groups: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for (i, (p, h)) in hashed.iter().enumerate() {
            if self.stopped() {
                return;
            }
            if let Some(h) = h {
                groups.entry(h.clone()).or_default().push(p.clone());
            }
            self.progress(i + 1, total, "Hash számítás");
            if (i + 1) % 20 == 0 {
                self.log(&format!("[HASH] [{}/{}]", i + 1, total), LogTag::Hash);
            }
        }

        // Determinisztikus sorrend: hash szerint rendezve.
        let mut ordered: Vec<(String, Vec<PathBuf>)> = groups
            .into_iter()
            .filter(|(_, paths)| paths.len() > 1)
            .collect();
        for (_, paths) in ordered.iter_mut() {
            paths.sort();
        }
        ordered.sort_by(|a, b| a.0.cmp(&b.0));

        let count = ordered.len();
        let mut dup_files = 0usize;
        let mut dup_bytes = 0u64;
        for (h, paths) in &ordered {
            dup_files += paths.len();
            dup_bytes += paths
                .iter()
                .filter_map(|p| fsutil::getsize(p))
                .sum::<u64>();
            self.add_dup_group(h, paths);
        }

        self.log(
            &format!(
                "[KÉSZ] {count} duplikátum csoport, {dup_files} fájl ({}).",
                format_bytes_human(dup_bytes)
            ),
            if count == 0 {
                LogTag::Success
            } else {
                LogTag::Warning
            },
        );
    }

    fn add_dup_group(&self, h: &str, paths: &[PathBuf]) {
        // Csoport-fej: "HASH: abcdef12... (N db)"
        // group_id = TELJES hash (a 8-char prefix ütközhetne és összeolvasztana
        // két eltérő csoportot az UI-ban).
        let prefix: String = h.chars().take(8).collect();
        let label = format!("HASH: {prefix}... ({} db)", paths.len());
        let group_id = format!("dup_{h}");
        self.add_result(ResultRow {
            group_label: Some(label.clone()),
            rel: label,
            path: String::new(),
            info: String::new(),
            group_id: Some(group_id.clone()),
        });
        for p in paths {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.add_result(ResultRow {
                group_label: None,
                rel: name,
                path: p.to_string_lossy().into_owned(),
                info: "DUPLIKÁTUM".to_string(),
                group_id: Some(group_id.clone()),
            });
        }
    }

    // ----------------------------------------------------------------
    //  COMPARE / SYNC
    // ----------------------------------------------------------------
    fn run_compare_sync(
        &self,
        p: RunParams,
        src_entries: &[Entry],
        tgt_entries: &[Entry],
    ) {
        // rel -> abs_path és rel -> size map-ek.
        let mut src_rel_map: HashMap<String, PathBuf> = HashMap::new();
        let mut src_size_map: HashMap<String, u64> = HashMap::new();
        for e in src_entries {
            src_rel_map.insert(e.rel.clone(), e.abs.clone());
            src_size_map.insert(e.rel.clone(), e.size);
        }
        let mut tgt_rel_map: HashMap<String, PathBuf> = HashMap::new();
        let mut tgt_size_map: HashMap<String, u64> = HashMap::new();
        for e in tgt_entries {
            tgt_rel_map.insert(e.rel.clone(), e.abs.clone());
            tgt_size_map.insert(e.rel.clone(), e.size);
        }

        // Összes rel út halmaza (BTreeSet determinisztikus sorrendért).
        let mut all_rels: BTreeSet<String> = BTreeSet::new();
        for k in src_rel_map.keys() {
            all_rels.insert(k.clone());
        }
        for k in tgt_rel_map.keys() {
            all_rels.insert(k.clone());
        }

        let mut actions: Vec<(&'static str, String)> = Vec::new();
        let mut needs_hash: Vec<String> = Vec::new();

        for rel in &all_rels {
            let in_src = src_rel_map.contains_key(rel);
            let in_tgt = tgt_rel_map.contains_key(rel);
            if in_src && !in_tgt {
                actions.push(("COPY", rel.clone()));
            } else if in_tgt && !in_src {
                actions.push(("DELETE", rel.clone()));
            } else if in_src && in_tgt {
                let ss = src_size_map[rel];
                let ts = tgt_size_map[rel];
                if ss != ts {
                    actions.push(("UPDATE", rel.clone()));
                } else if p.strict {
                    needs_hash.push(rel.clone());
                } else {
                    // Módosítási idő összehasonlítás (>2mp eltérés → hash).
                    let st = fsutil::getmtime(&src_rel_map[rel]);
                    let tt = fsutil::getmtime(&tgt_rel_map[rel]);
                    match (st, tt) {
                        (Some(s), Some(t)) => {
                            if (s - t).abs() > 2.0 {
                                needs_hash.push(rel.clone());
                            }
                        }
                        _ => needs_hash.push(rel.clone()),
                    }
                }
            }
        }

        // --- Módosult fájlok hash ellenőrzése ---
        if !needs_hash.is_empty() {
            self.log(
                &format!("--- Hash ellenőrzés {} fájlra ---", needs_hash.len()),
                LogTag::Info,
            );
            // Minden rel-hez két feladat: src + tgt oldal.
            let mut jobs: Vec<(bool, String, PathBuf)> = Vec::new(); // (is_src, rel, path)
            for r in &needs_hash {
                if let Some(sp) = src_rel_map.get(r) {
                    jobs.push((true, r.clone(), sp.clone()));
                }
                if let Some(tp) = tgt_rel_map.get(r) {
                    jobs.push((false, r.clone(), tp.clone()));
                }
            }
            let total_hashes = jobs.len();
            let bytes_total: u64 = jobs
                .iter()
                .filter_map(|(_, _, path)| fsutil::getsize(path))
                .sum();

            let stop = self.stop.clone();
            let bytes_done = Arc::new(AtomicU64::new(0));
            let reporter =
                self.spawn_byte_reporter(bytes_done.clone(), bytes_total, "Hashelés", None);
            let hashed: Vec<(bool, String, Option<String>)> = jobs
                .par_iter()
                .map(|(is_src, rel, path)| {
                    if stop.load(Ordering::Relaxed) {
                        return (*is_src, rel.clone(), None);
                    }
                    (
                        *is_src,
                        rel.clone(),
                        fast_hash_progress(path, false, &bytes_done, &stop),
                    )
                })
                .collect();
            reporter.stop_and_join();

            if self.stopped() {
                return;
            }

            // (is_src, rel) -> hash map.
            let mut hash_store: HashMap<(bool, String), String> = HashMap::new();
            for (i, (is_src, rel, h)) in hashed.iter().enumerate() {
                self.progress(i + 1, total_hashes, "Hash elemzés");
                if let Some(h) = h {
                    hash_store.insert((*is_src, rel.clone()), h.clone());
                }
            }
            for r in &needs_hash {
                let s_hash = hash_store.get(&(true, r.clone())).cloned();
                let t_hash = hash_store.get(&(false, r.clone())).cloned();
                if s_hash != t_hash {
                    actions.push(("UPDATE", r.clone()));
                }
            }
        }

        // ----------------------------------------------------------------
        //  ÁTNEVEZÉS DETEKTÁLÁS
        // ----------------------------------------------------------------
        let mut rename_map: HashMap<String, String> = HashMap::new();
        if p.rename_detect {
            let copy_rels: Vec<String> = actions
                .iter()
                .filter(|(a, _)| *a == "COPY")
                .map(|(_, r)| r.clone())
                .collect();
            if !copy_rels.is_empty() {
                rename_map = build_rename_map(
                    &copy_rels,
                    &src_rel_map,
                    &tgt_rel_map,
                    &self.tx,
                    &self.stop,
                );
            }
            if self.stopped() {
                return;
            }
        }

        // Átnevezett fájlok kiszedése a COPY listából; régi tgt fájlok a
        // DELETE listából. RENAME akciók hozzáadása.
        let rename_src_rels: HashSet<String> = rename_map.keys().cloned().collect();
        let rename_tgt_rels: HashSet<String> = rename_map.values().cloned().collect();

        let mut final_actions: Vec<(&'static str, String)> = Vec::new();
        for (act, rel) in &actions {
            if *act == "COPY" && rename_src_rels.contains(rel) {
                final_actions.push(("RENAME", rel.clone()));
            } else if *act == "DELETE" && rename_tgt_rels.contains(rel) {
                // kihagyjuk — átnevezéskor kezeljük
            } else {
                final_actions.push((*act, rel.clone()));
            }
        }
        for src_rel in &rename_src_rels {
            if !final_actions
                .iter()
                .any(|(a, r)| *a == "RENAME" && r == src_rel)
            {
                final_actions.push(("RENAME", src_rel.clone()));
            }
        }
        final_actions.sort_by(|a, b| a.1.cmp(&b.1));

        let actions = final_actions;
        let total_actions = actions.len();
        if total_actions == 0 {
            self.log(
                "[INFO] A fájlok tökéletesen megegyeznek.",
                LogTag::Success,
            );
        }

        let mut n_copied = 0usize;
        let mut n_updated = 0usize;
        let mut n_deleted = 0usize;
        let mut n_renamed = 0usize;
        let mut n_errors = 0usize;
        let mut bytes_moved = 0u64;

        for (i, (act, rel)) in actions.iter().enumerate() {
            if self.stopped() {
                return;
            }
            self.progress(i + 1, total_actions, "Feldolgozás");

            let s_path = src_rel_map.get(rel);
            let t_path: Option<PathBuf> = if *act == "DELETE" {
                tgt_rel_map.get(rel).cloned()
            } else {
                p.target.as_ref().map(|t| t.join(rel))
            };

            if p.mode == Mode::Compare {
                let state = match *act {
                    "COPY" => "HIÁNYZIK",
                    "DELETE" => "TÖRÖLHETŐ",
                    "UPDATE" => "ELTÉR",
                    "RENAME" => "ÁTNEVEZENDŐ",
                    _ => "UNKNOWN",
                };
                let display_path: PathBuf = if *act == "RENAME" {
                    let old_tgt_rel =
                        rename_map.get(rel).cloned().unwrap_or_else(|| "?".into());
                    tgt_rel_map
                        .get(&old_tgt_rel)
                        .cloned()
                        .or_else(|| t_path.clone())
                        .unwrap_or_default()
                } else {
                    t_path
                        .clone()
                        .or_else(|| s_path.cloned())
                        .unwrap_or_default()
                };

                if *act == "RENAME" {
                    let old_tgt_rel =
                        rename_map.get(rel).cloned().unwrap_or_else(|| "?".into());
                    self.log(
                        &format!("[COMPARE] RENAME: '{old_tgt_rel}' → '{rel}'"),
                        LogTag::Rename,
                    );
                } else {
                    self.log(&format!("[COMPARE] {act}: {rel}"), LogTag::Warning);
                }
                self.add_result(ResultRow {
                    group_label: None,
                    rel: rel.clone(),
                    path: display_path.to_string_lossy().into_owned(),
                    info: state.to_string(),
                    group_id: None,
                });
            } else {
                // SYNC
                match self.sync_action(
                    *act,
                    rel,
                    s_path,
                    &t_path,
                    &rename_map,
                    &tgt_rel_map,
                    p.target.as_deref(),
                ) {
                    Ok(moved) => {
                        bytes_moved += moved;
                        match *act {
                            "COPY" => n_copied += 1,
                            "UPDATE" => n_updated += 1,
                            "DELETE" => n_deleted += 1,
                            "RENAME" => n_renamed += 1,
                            _ => {}
                        }
                    }
                    Err(e) => {
                        // Megszakításkor ne logoljunk minden fájlt HIBÁ-nak.
                        if self.stopped()
                            && e.kind() == std::io::ErrorKind::Interrupted
                        {
                            return;
                        }
                        n_errors += 1;
                        let disp = t_path
                            .clone()
                            .or_else(|| s_path.cloned())
                            .unwrap_or_default();
                        self.add_result(ResultRow {
                            group_label: None,
                            rel: rel.clone(),
                            path: disp.to_string_lossy().into_owned(),
                            info: "HIBA".to_string(),
                            group_id: None,
                        });
                        self.log(&format!("[HIBA] {act} {rel}: {e}"), LogTag::Error);
                    }
                }
            }
        }

        if p.mode == Mode::Sync && !self.stopped() {
            // Több sorba tördelve, vesszők nélkül — az egui Label a '\n'-t
            // több sorban jeleníti meg, a logfájlba is így kerül.
            let stat = match p.lang {
                Lang::En => format!(
                    "[STAT] Copied: {n_copied}\nUpdated: {n_updated}\nRenamed: {n_renamed}\nDeleted: {n_deleted}\nErrors: {n_errors}\nTotal: {}",
                    format_bytes_human(bytes_moved)
                ),
                _ => format!(
                    "[STAT] Másolva: {n_copied}\nFrissítve: {n_updated}\nÁtnevezve: {n_renamed}\nTörölve: {n_deleted}\nHiba: {n_errors}\nÖsszesen: {}",
                    format_bytes_human(bytes_moved)
                ),
            };
            self.log(
                &stat,
                if n_errors == 0 {
                    LogTag::Success
                } else {
                    LogTag::Warning
                },
            );
        }

        // --- Mappastruktúra tükrözése (vagy ellenőrzése) ---
        // FONTOS: csak akkor rekurzív, ha a scan is az volt — különben
        // nem-rekurzív módban is törölné/létrehozná az almappákat.
        if (p.mode == Mode::Sync || p.mode == Mode::Compare) && !self.stopped() {
            if let Some(t) = p.target.as_deref() {
                self.mirror_dirs(t, &p.source, p.mode, p.recursive);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_action(
        &self,
        act: &'static str,
        rel: &str,
        s_path: Option<&PathBuf>,
        t_path: &Option<PathBuf>,
        rename_map: &HashMap<String, String>,
        tgt_rel_map: &HashMap<String, PathBuf>,
        target: Option<&Path>,
    ) -> std::io::Result<u64> {
        match act {
            "COPY" | "UPDATE" => {
                let sp = s_path.ok_or_else(|| std::io::Error::other("nincs forrás"))?;
                let tp = t_path
                    .as_ref()
                    .ok_or_else(|| std::io::Error::other("nincs cél"))?;
                let size = fsutil::getsize(sp).unwrap_or(0);
                let moved = if size >= LARGE_FILE_THRESHOLD {
                    // Nagy fájl: élő, bájt-alapú másolási progress.
                    let bytes_done = Arc::new(AtomicU64::new(0));
                    let reporter = self.spawn_byte_reporter(
                        bytes_done.clone(),
                        size,
                        "Másolás",
                        Some(rel.to_string()),
                    );
                    let res =
                        fsutil::copy2_progress(sp, tp, &bytes_done, &self.stop);
                    reporter.stop_and_join();
                    res?
                } else {
                    if self.stopped() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::Interrupted,
                            "megszakítva",
                        ));
                    }
                    fsutil::copy2_progress(sp, tp, &Arc::new(AtomicU64::new(0)), &self.stop)?
                };
                let state = if act == "COPY" { "MÁSOLVA" } else { "FRISSÍTVE" };
                self.add_result(ResultRow {
                    group_label: None,
                    rel: rel.to_string(),
                    path: tp.to_string_lossy().into_owned(),
                    info: state.to_string(),
                    group_id: None,
                });
                self.log(&format!("[{act}] {rel}"), LogTag::Success);
                Ok(moved)
            }
            "RENAME" => {
                if self.stopped() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "megszakítva",
                    ));
                }
                if let Some(old_tgt_rel) = rename_map.get(rel) {
                    if let (Some(old_abs), Some(target)) =
                        (tgt_rel_map.get(old_tgt_rel), target)
                    {
                        let new_abs = target.join(rel);
                        if new_abs.exists() {
                            // Cél már létezik (verseny / duplikált név) — ne írjuk felül.
                            self.log(
                                &format!("[RENAME SKIP] '{rel}' már létezik"),
                                LogTag::Warning,
                            );
                            return Ok(0);
                        }
                        if let Some(parent) = new_abs.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        std::fs::rename(old_abs, &new_abs)?;
                        self.add_result(ResultRow {
                            group_label: None,
                            rel: rel.to_string(),
                            path: new_abs.to_string_lossy().into_owned(),
                            info: "ÁTNEVEZVE".to_string(),
                            group_id: None,
                        });
                        self.log(
                            &format!("[RENAME] '{old_tgt_rel}' → '{rel}'"),
                            LogTag::Rename,
                        );
                    }
                }
                Ok(0)
            }
            "DELETE" => {
                if self.stopped() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "megszakítva",
                    ));
                }
                if let Some(tp) = t_path {
                    if fsutil::exists(tp) {
                        fsutil::remove_force(tp)?;
                    }
                    self.add_result(ResultRow {
                        group_label: None,
                        rel: rel.to_string(),
                        path: tp.to_string_lossy().into_owned(),
                        info: "TÖRÖLVE".to_string(),
                        group_id: None,
                    });
                    self.log(&format!("[DELETE] {rel}"), LogTag::Error);
                }
                Ok(0)
            }
            _ => Ok(0),
        }
    }

    fn mirror_dirs(&self, target: &Path, source: &Path, mode: Mode, recursive: bool) {
        self.log("[INFO] Mappastruktúra ellenőrzése...", LogTag::Info);
        let src_dirs: HashSet<String> = fsutil::collect_dirs(source, recursive)
            .into_iter()
            .collect();
        let tgt_dirs: HashSet<String> = fsutil::collect_dirs(target, recursive)
            .into_iter()
            .collect();

        // Felesleges mappák törlése (legmélyebbtől felfelé).
        let mut to_delete: Vec<String> = tgt_dirs
            .iter()
            .filter(|d| !src_dirs.contains(*d))
            .cloned()
            .collect();
        to_delete.sort_by_key(|d| d.matches('\\').count());
        to_delete.reverse();
        for d in to_delete {
            if self.stopped() {
                return;
            }
            let t_dir = target.join(&d);
            if fsutil::exists(&t_dir) {
                if mode == Mode::Sync {
                    // Megpróbáljuk törölni, és mindenképp logoljuk az eredményt vagy a hibát
                    match std::fs::remove_dir_all(&t_dir) {
                        Ok(_) => self.log(&format!("[RM DIR] {d}"), LogTag::Error),
                        Err(e) => {
                            // Hátha csak readonly vagy valami más egyszerű ok
                            crate::fsutil::clear_readonly(&t_dir).ok();
                            if let Err(e2) = std::fs::remove_dir(&t_dir) {
                                self.log(&format!("[RM DIR HIBA] {d}: {e2} (eredeti: {e})"), LogTag::Error);
                            } else {
                                self.log(&format!("[RM DIR] {d} (force)"), LogTag::Error);
                            }
                        }
                    }
                } else {
                    self.log(&format!("[COMPARE] TÖRÖLHETŐ MAPPA: {d}"), LogTag::Warning);
                    self.add_result(ResultRow {
                        group_label: None,
                        rel: d.clone(),
                        path: t_dir.to_string_lossy().into_owned(),
                        info: "TÖRÖLHETŐ MAPPA".to_string(),
                        group_id: None,
                    });
                }
            } else if mode == Mode::Sync {
                self.log(&format!("[RM DIR SKIP] {d} - nem létezik a célon"), LogTag::Warning);
            }
        }

        // Hiányzó mappák létrehozása (legsekélyestől lefelé).
        let mut to_create: Vec<String> = src_dirs
            .iter()
            .filter(|d| !tgt_dirs.contains(*d))
            .cloned()
            .collect();
        to_create.sort_by_key(|d| d.matches('\\').count());
        for d in to_create {
            if self.stopped() {
                return;
            }
            let t_dir = target.join(&d);
            if mode == Mode::Sync {
                if std::fs::create_dir_all(&t_dir).is_ok() {
                    self.log(&format!("[MK DIR] {d}"), LogTag::Success);
                }
            } else {
                self.log(&format!("[COMPARE] HIÁNYZÓ MAPPA: {d}"), LogTag::Success);
                self.add_result(ResultRow {
                    group_label: None,
                    rel: d.clone(),
                    path: t_dir.to_string_lossy().into_owned(),
                    info: "HIÁNYZÓ MAPPA".to_string(),
                    group_id: None,
                });
            }
        }
    }
}

fn format_bytes_human(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", b)
    } else {
        format!("{:.1} {}", v, UNITS[i])
    }
}

/// Panic payload olvasható szöveggé alakítása.
fn panic_message(p: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<&'static str>() {
        return (*s).to_string();
    }
    if let Some(s) = p.downcast_ref::<String>() {
        return s.clone();
    }
    "<ismeretlen panic>".to_string()
}

#[cfg(test)]
mod integration_tests {
    //! A teljes worker `run()` folyamat tesztelése valódi temp mappákon.
    //! Ezek a legfontosabb tesztek: igazolják, hogy a Rust port funkcionálisan
    //! megegyezik a Python eredetivel (compare/sync/dup + átnevezés-detektálás).
    use super::*;
    use std::sync::mpsc;
    use std::sync::Arc;

    fn run_worker(p: RunParams) -> Vec<UiEvent> {
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            tx,
            stop: Arc::new(AtomicBool::new(false)),
        };
        worker.run(p);
        rx.try_iter().collect()
    }

    fn tmpdir(prefix: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("{prefix}_{nanos}"));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// Összefogja a COPY/DELETE/UPDATE/RENAME akciókat az eseményekből.
    fn collect_actions(events: &[UiEvent]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for e in events {
            if let UiEvent::AddResult(r) = e {
                out.push((r.info.clone(), r.rel.clone()));
            }
        }
        out
    }

    #[test]
    fn compare_detects_missing_extra_and_identical() {
        let src = tmpdir("sp_cmp_src");
        let tgt = tmpdir("sp_cmp_tgt");
        // src: a.txt (csak forrás), b.txt (megegyezik), c.txt (eltér)
        std::fs::write(src.join("a.txt"), b"only-src").unwrap();
        std::fs::write(src.join("b.txt"), b"same").unwrap();
        std::fs::write(src.join("c.txt"), b"src-content").unwrap();
        // tgt: b.txt (megegyezik), c.txt (más tartalom), d.txt (csak cél)
        std::fs::write(tgt.join("b.txt"), b"same").unwrap();
        std::fs::write(tgt.join("c.txt"), b"different").unwrap();
        std::fs::write(tgt.join("d.txt"), b"only-tgt").unwrap();

        let events = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Compare,
            recursive: true,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });
        let actions = collect_actions(&events);

        // a.txt HIÁNYZIK (csak src), d.txt TÖRÖLHETŐ (csak tgt),
        // c.txt ELTÉR (méretkülönbség). b.txt nem jelenik meg (megegyezik).
        assert!(actions.iter().any(|(s, r)| s == "HIÁNYZIK" && r == "a.txt"));
        assert!(actions.iter().any(|(s, r)| s == "TÖRÖLHETŐ" && r == "d.txt"));
        assert!(actions.iter().any(|(s, r)| s == "ELTÉR" && r == "c.txt"));
        assert!(!actions.iter().any(|(_, r)| r == "b.txt"));

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&tgt).ok();
    }

    #[test]
    fn sync_copies_and_deletes() {
        let src = tmpdir("sp_sync_src");
        let tgt = tmpdir("sp_sync_tgt");
        std::fs::write(src.join("copy_me.txt"), b"new file").unwrap();
        std::fs::write(tgt.join("delete_me.txt"), b"stale").unwrap();
        // common.txt megegyezik — nem módosul
        std::fs::write(src.join("common.txt"), b"shared").unwrap();
        std::fs::write(tgt.join("common.txt"), b"shared").unwrap();

        let events = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Sync,
            recursive: true,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });
        let actions = collect_actions(&events);

        // copy_me.txt MÁSOLVA, delete_me.txt TÖRÖLVE.
        assert!(actions.iter().any(|(s, r)| s == "MÁSOLVA" && r == "copy_me.txt"));
        assert!(actions.iter().any(|(s, r)| s == "TÖRÖLVE" && r == "delete_me.txt"));
        // common.txt nem szerepel (megegyezik).
        assert!(!actions.iter().any(|(_, r)| r == "common.txt"));

        // Tényleges fájlrendszer állapot ellenőrzése.
        assert!(tgt.join("copy_me.txt").exists());
        assert!(!tgt.join("delete_me.txt").exists());
        assert!(tgt.join("common.txt").exists());

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&tgt).ok();
    }

    #[test]
    fn sync_creates_subdirectories() {
        let src = tmpdir("sp_sync_sub_src");
        let tgt = tmpdir("sp_sync_sub_tgt");
        std::fs::create_dir_all(src.join("deep").join("nested")).unwrap();
        std::fs::write(src.join("deep").join("nested").join("f.txt"), b"x").unwrap();

        let _events = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Sync,
            recursive: true,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });

        assert!(tgt.join("deep").join("nested").join("f.txt").exists());

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&tgt).ok();
    }

    #[test]
    fn nonrecursive_does_not_touch_subdirs() {
        let src = tmpdir("sp_nr_src");
        let tgt = tmpdir("sp_nr_tgt");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("top.txt"), b"top").unwrap();
        std::fs::write(src.join("sub").join("inner.txt"), b"inner").unwrap();
        // Mélyen lévő extra: tgt/sub/deep_extra — a sub mindkét oldalon
        // létezik, a deep_extra csak a célban, mélyen. Nem-rekurzív módban
        // ehhez nem nyúlunk (csak legfelső szintet tükrözünk).
        std::fs::create_dir_all(tgt.join("sub").join("deep_extra")).unwrap();
        std::fs::write(
            tgt.join("sub").join("deep_extra").join("old.txt"),
            b"old",
        )
        .unwrap();

        let _events = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Sync,
            recursive: false,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });

        // top.txt átmásolva, de sub/inner.txt NEM (nem rekurzív),
        // és a mélyen lévő extra megmarad.
        assert!(tgt.join("top.txt").exists());
        assert!(!tgt.join("sub").join("inner.txt").exists());
        assert!(tgt.join("sub").join("deep_extra").exists());

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&tgt).ok();
    }

    #[test]
    fn nonrecursive_still_mirrors_top_level_dirs() {
        // Legfelső szintű tükrözés megmarad: extra top-dir törlődik,
        // hiányzó top-dir létrejön (üresen).
        let src = tmpdir("sp_nr2_src");
        let tgt = tmpdir("sp_nr2_tgt");
        std::fs::create_dir_all(src.join("newtop")).unwrap();
        std::fs::create_dir_all(tgt.join("extratop")).unwrap();

        let _events = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Sync,
            recursive: false,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });

        assert!(!tgt.join("extratop").exists());
        assert!(tgt.join("newtop").exists());

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&tgt).ok();
    }

    #[test]
    fn dup_group_id_uses_full_hash() {
        // Két külön csoport azonos 8-char prefixszel se olvadhat össze —
        // a group_id a teljes hash.
        let src = tmpdir("sp_dup_gid");
        std::fs::write(src.join("a1.txt"), b"content-alpha-1").unwrap();
        std::fs::write(src.join("a2.txt"), b"content-alpha-1").unwrap();
        std::fs::write(src.join("b1.txt"), b"content-beta-2!!").unwrap();
        std::fs::write(src.join("b2.txt"), b"content-beta-2!!").unwrap();

        let events = run_worker(RunParams {
            source: src.clone(),
            target: None,
            mode: Mode::Dup,
            recursive: true,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });
        let mut gids: HashSet<String> = HashSet::new();
        for e in &events {
            if let UiEvent::AddResult(r) = e {
                if r.is_group_header() {
                    let gid = r.group_id.clone().unwrap();
                    assert!(gid.len() > 12, "group_id teljes hash kell: {gid}");
                    assert!(gids.insert(gid), "duplikált group_id!");
                }
            }
        }
        assert_eq!(gids.len(), 2);
        std::fs::remove_dir_all(&src).ok();
    }

    #[test]
    fn dup_finds_identical_files() {
        let src = tmpdir("sp_dup_src");
        // Két azonos tartalmú fájl (azonos méret + hash) → egy csoport.
        std::fs::write(src.join("orig.txt"), b"duplicate content here").unwrap();
        std::fs::write(src.join("copy.txt"), b"duplicate content here").unwrap();
        // Egy egyedi fájl — nem duplikátum.
        std::fs::write(src.join("unique.txt"), b"totally different").unwrap();

        let events = run_worker(RunParams {
            source: src.clone(),
            target: None,
            mode: Mode::Dup,
            recursive: true,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });

        // Egy csoport-fejnek kell lennie ("HASH: ..."), és két DUPLIKÁTUM levél.
        let dup_leaves: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                UiEvent::AddResult(r) if !r.is_group_header() && r.info == "DUPLIKÁTUM" => {
                    Some(r.rel.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(dup_leaves.len(), 2, "két duplikátum levél kell");
        assert!(dup_leaves.contains(&"orig.txt".to_string()));
        assert!(dup_leaves.contains(&"copy.txt".to_string()));

        // Kész üzenet ellenőrzése.
        let done = events.iter().any(|e| matches!(
            e,
            UiEvent::Log {
                tag: LogTag::Warning,
                ..
            }
        ));
        assert!(done);

        std::fs::remove_dir_all(&src).ok();
    }

    #[test]
    fn rename_detection_recognizes_moved_file() {
        // src: f1.txt tartalom "X". tgt: f2.txt (más név) azonos tartalom "X".
        // rename_detect nélkül: f1.txt HIÁNYZIK, f2.txt TÖRÖLHETŐ.
        // rename_detect-tel: f1.txt ÁTNEVEZENDŐ (a f2.txt azonos hash-sel).
        let src = tmpdir("sp_ren_src");
        let tgt = tmpdir("sp_ren_tgt");
        let content = b"rename-me content payload that is identical";
        std::fs::write(src.join("f1.txt"), content).unwrap();
        std::fs::write(tgt.join("f2.txt"), content).unwrap();

        let events = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Compare,
            recursive: true,
            strict: false,
            rename_detect: true,
            lang: Lang::Hu,
        });
        let actions = collect_actions(&events);

        // f1.txt ÁTNEVEZENDŐ legyen, nem HIÁNYZIK.
        assert!(
            actions.iter().any(|(s, r)| s == "ÁTNEVEZENDŐ" && r == "f1.txt"),
            "rename-detektálás: {actions:?}"
        );
        assert!(!actions.iter().any(|(s, r)| s == "HIÁNYZIK" && r == "f1.txt"));

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&tgt).ok();
    }

    #[test]
    fn strict_mode_uses_full_hash() {
        // Két fájl azonos mérettel de eltérő tartalommal: strict nélkül
        // (és közel azonos mtime) megegyeznek; strict-tel hash eltér → UPDATE.
        let src = tmpdir("sp_strict_src");
        let tgt = tmpdir("sp_strict_tgt");
        // 1 bájtos különbség azonos hosszon.
        std::fs::write(src.join("h.txt"), b"AAAAAAAAAA").unwrap();
        std::fs::write(tgt.join("h.txt"), b"AAAAAAAAAB").unwrap();
        // mtime szinkronizálása, hogy a >2mp szabály ne aktiválódjon.
        let now = filetime::FileTime::from_unix_time(1_700_000_000, 0);
        let _ = filetime::set_file_mtime(src.join("h.txt"), now);
        let _ = filetime::set_file_mtime(tgt.join("h.txt"), now);

        // strict nélkül: mtime közel azonos → nem kell hash → nem ELTÉR.
        let events_nonstrict = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Compare,
            recursive: true,
            strict: false,
            rename_detect: false,
            lang: Lang::Hu,
        });
        let actions_ns = collect_actions(&events_nonstrict);
        assert!(
            !actions_ns.iter().any(|(s, r)| s == "ELTÉR" && r == "h.txt"),
            "strict nélkül ne legyen ELTÉR: {actions_ns:?}"
        );

        // strict-tel: hash eltér → ELTÉR.
        let events_strict = run_worker(RunParams {
            source: src.clone(),
            target: Some(tgt.clone()),
            mode: Mode::Compare,
            recursive: true,
            strict: true,
            rename_detect: false,
            lang: Lang::Hu,
        });
        let actions_s = collect_actions(&events_strict);
        assert!(
            actions_s.iter().any(|(s, r)| s == "ELTÉR" && r == "h.txt"),
            "strict-tel ELTÉR kell: {actions_s:?}"
        );

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&tgt).ok();
    }
}
