//! Átnevezés detektálás — a Python `_build_rename_map()` megfelelője.
//!
//! Logika: ha egy src fájlnak nincs párja a célban (COPY akció), de van a
//! célban azonos méretű fájl más névvel, akkor teljes hash egyezés esetén
//! az RENAME akciót választjuk COPY helyett.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;

use rayon::prelude::*;

use crate::events::{LogTag, UiEvent};
use crate::fsutil;
use crate::hash::fast_hash_progress;

/// Visszaad egy map-et: src_rel -> tgt_rel_old
/// (forrás relatív út -> cél jelenlegi relatív út, amit át kell nevezni).
#[allow(clippy::too_many_arguments)]
pub fn build_rename_map(
    copy_rels: &[String],
    src_rel_map: &HashMap<String, PathBuf>,
    tgt_rel_map: &HashMap<String, PathBuf>,
    tx: &Sender<UiEvent>,
    stop: &std::sync::Arc<AtomicBool>,
) -> HashMap<String, String> {
    if copy_rels.is_empty() {
        return HashMap::new();
    }

    // Cél fájlok méret szerint csoportosítva: size -> [tgt_rel, ...]
    let mut tgt_size_index: HashMap<u64, Vec<String>> = HashMap::new();
    for (tgt_rel, tgt_path) in tgt_rel_map {
        if let Some(sz) = fsutil::getsize(tgt_path) {
            tgt_size_index.entry(sz).or_default().push(tgt_rel.clone());
        }
    }

    // Csak azok a COPY-ok érdekesek, ahol van méret-egyező tgt fájl.
    let mut rename_candidates: Vec<(String, Vec<String>)> = Vec::new();
    for src_rel in copy_rels {
        if let Some(src_path) = src_rel_map.get(src_rel) {
            if let Some(src_sz) = fsutil::getsize(src_path) {
                if let Some(cands) = tgt_size_index.get(&src_sz) {
                    if !cands.is_empty() {
                        rename_candidates.push((src_rel.clone(), cands.clone()));
                    }
                }
            }
        }
    }

    if rename_candidates.is_empty() {
        return HashMap::new();
    }

    let _ = tx.send(UiEvent::Log {
        text: format!(
            "[RENAME] {} lehetséges átnevezés vizsgálata hash-sel...",
            rename_candidates.len()
        ),
        tag: LogTag::Rename,
    });

    // Összes érintett fájl hash-elése (halmaz, nincs duplikáció).
    // Csak azokat a tgt fájlokat hash-eljük, amik tényleg jelöltek —
    // ne az egész célmappát.
    let mut candidate_tgt_rels: HashSet<String> = HashSet::new();
    for (_, cands) in &rename_candidates {
        for c in cands {
            candidate_tgt_rels.insert(c.clone());
        }
    }
    let mut paths_to_hash: HashSet<PathBuf> = HashSet::new();
    for (src_rel, _) in &rename_candidates {
        if let Some(sp) = src_rel_map.get(src_rel) {
            paths_to_hash.insert(sp.clone());
        }
    }
    for c in &candidate_tgt_rels {
        if let Some(tp) = tgt_rel_map.get(c) {
            paths_to_hash.insert(tp.clone());
        }
    }

    let paths_vec: Vec<PathBuf> = paths_to_hash.into_iter().collect();
    let total = paths_vec.len();
    let bytes_total: u64 = paths_vec.iter().filter_map(|p| fsutil::getsize(p)).sum();
    let bytes_done = AtomicU64::new(0);

    // Élő progress a rename-hashről is (eddig csendben állt az UI nagy szetteknél).
    let stop_c = stop.clone();
    let bytes_done_ref = &bytes_done;
    let hashed: Vec<(PathBuf, Option<String>)> = paths_vec
        .par_iter()
        .map(|p| {
            if stop_c.load(Ordering::Relaxed) {
                return (p.clone(), None);
            }
            (
                p.clone(),
                fast_hash_progress(p, false, bytes_done_ref, &stop_c),
            )
        })
        .collect();

    // Záró bájt-progress (ha a reporter nincs, a worker úgyis mutatja).
    let _ = tx.send(UiEvent::ProgressBytes {
        bytes_done: bytes_done.load(Ordering::Relaxed),
        bytes_total,
        phase: "Átnevezés vizsgálat".to_string(),
        file: None,
        speed_bps: 0,
        eta_secs: None,
    });
    let _ = tx.send(UiEvent::Progress {
        current: total,
        total,
        phase: "Átnevezés vizsgálat".to_string(),
    });

    if stop.load(Ordering::Relaxed) {
        return HashMap::new();
    }

    // abs_path -> hash (csak a jelölt tgt fájlokra szűkített index!)
    let mut hash_results: HashMap<PathBuf, String> = HashMap::new();
    for (p, h) in &hashed {
        if let Some(h) = h {
            hash_results.insert(p.clone(), h.clone());
        }
    }

    // Cél hash -> [tgt_rel] index — CSAK a jelöltekből, nem az egész mappából.
    let mut tgt_hash_to_rel: HashMap<String, Vec<String>> = HashMap::new();
    for c in &candidate_tgt_rels {
        if let Some(tp) = tgt_rel_map.get(c) {
            if let Some(h) = hash_results.get(tp) {
                tgt_hash_to_rel
                    .entry(h.clone())
                    .or_default()
                    .push(c.clone());
            }
        }
    }
    // Determinisztikus párosítás: rendezzük a jelölt listákat.
    for v in tgt_hash_to_rel.values_mut() {
        v.sort();
    }

    // Párosítás. A Python:
    //   for src_rel, _ in rename_candidates:
    //       src_h = hash_results.get(src_path)
    //       for tgt_rel in tgt_hash_to_rel.get(src_h, []):
    //           if tgt_rel not in used_tgt and tgt_rel not in src_rel_map:
    //               rename_map[src_rel] = tgt_rel
    //               used_tgt.add(tgt_rel); break
    let src_rel_set: HashSet<&String> = src_rel_map.keys().collect();
    let mut rename_map: HashMap<String, String> = HashMap::new();
    let mut used_tgt: HashSet<String> = HashSet::new();

    let mut ordered: Vec<&String> = rename_candidates.iter().map(|(r, _)| r).collect();
    ordered.sort();
    for src_rel in ordered {
        let src_path = match src_rel_map.get(src_rel) {
            Some(p) => p,
            None => continue,
        };
        let src_h = match hash_results.get(src_path) {
            Some(h) => h,
            None => continue,
        };
        let cands = match tgt_hash_to_rel.get(src_h) {
            Some(c) => c,
            None => continue,
        };
        for tgt_rel in cands {
            if !used_tgt.contains(tgt_rel) && !src_rel_set.contains(tgt_rel) {
                rename_map.insert(src_rel.clone(), tgt_rel.clone());
                used_tgt.insert(tgt_rel.clone());
                break;
            }
        }
    }

    if !rename_map.is_empty() {
        let _ = tx.send(UiEvent::Log {
            text: format!("[RENAME] {} átnevezés azonosítva.", rename_map.len()),
            tag: LogTag::Rename,
        });
    }

    rename_map
}
