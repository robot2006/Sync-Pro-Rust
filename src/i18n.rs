//! Kétnyelvű UI (HU default, EN) + beállítás mentése.
//!
//! A nyelv egy apró config fájlban marad meg (`lang=hu|en`), így újraindítás
//! után is az marad, amit utoljára választottál. Helye sorrendben:
//!   1. `%APPDATA%/SyncPro/syncpro.cfg` (Windows)
//!   2. `$XDG_CONFIG_HOME/syncpro/syncpro.cfg` vagy `~/.config/syncpro/...`
//!   3. fallback: exe melletti `syncpro.cfg`
//! Emellett az utoljára használt forrás/cél mappát is megjegyezzük.

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Hu,
    En,
}

impl Default for Lang {
    fn default() -> Self {
        Lang::Hu
    }
}

impl Lang {
    pub fn toggle(self) -> Self {
        match self {
            Lang::Hu => Lang::En,
            Lang::En => Lang::Hu,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Hu => "hu",
            Lang::En => "en",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "en" | "english" => Lang::En,
            _ => Lang::Hu,
        }
    }

    pub fn button_label(self) -> &'static str {
        match self {
            Lang::Hu => "EN 🇬🇧",
            Lang::En => "HU 🇭🇺",
        }
    }

    pub fn strings(self) -> &'static Strings {
        match self {
            Lang::Hu => &HU,
            Lang::En => &EN,
        }
    }
}

pub struct Strings {
    pub mode_compare: &'static str,
    pub mode_sync: &'static str,
    pub mode_dup: &'static str,
    pub recursive: &'static str,
    pub strict_hash: &'static str,
    pub rename_detect: &'static str,
    pub source: &'static str,
    pub target: &'static str,
    pub target_unused: &'static str,
    pub pick_source: &'static str,
    pub pick_target: &'static str,
    pub auto_del_dups: &'static str,
    pub delete_selected: &'static str,
    pub select_all: &'static str,
    pub select_none: &'static str,
    pub start: &'static str,
    pub stop: &'static str,
    pub result_list: &'static str,
    pub live_log: &'static str,
    pub col_group: &'static str,
    pub col_path: &'static str,
    pub col_status: &'static str,
    pub waiting: &'static str,
    pub stopped_by_user: &'static str,
    pub finished: &'static str,
    pub finished_popup: &'static str,
    pub stopping: &'static str,
    pub message: &'static str,
    pub error: &'static str,
    pub ok: &'static str,
    pub yes: &'static str,
    pub no: &'static str,
    pub no_source: &'static str,
    pub no_target: &'static str,
    pub same_src_tgt: &'static str,
    pub no_dups_in_list: &'static str,
    pub auto_del_confirm: &'static str,
    pub manual_del_confirm: &'static str, // {} fájl — format!-tal
    pub deleted_n_files: &'static str,    // {} fájl törölve.
    pub moved_to_trash_n: &'static str,   // [KÉSZ] {} fájl lomtárba helyezve.
    pub search_hint: &'static str,
    pub open_in_explorer: &'static str,
    pub save_log: &'static str,
    pub log_saved: &'static str,
    pub export_csv: &'static str,
    pub csv_saved: &'static str,
    pub stats_line: &'static str, // "N elem • M kijelölve" — két {} helyettesítéssel
    pub name_mismatch: &'static str, // forrásnév {}, célnév {} — két {} helyettesítéssel
}

const HU: Strings = Strings {
    mode_compare: "Összehasonlítás",
    mode_sync: "Tükör Szinkronizálás",
    mode_dup: "Duplikátum keresés",
    recursive: "Almappák (Rekurzív)",
    strict_hash: "Szigorú Hash (Lassabb)",
    rename_detect: "🔍 Átnevezés detektálás",
    source: "FORRÁS",
    target: "CÉL",
    target_unused: "CÉL: (duplikátum módban nem használt)",
    pick_source: "📂 Forrás mappa",
    pick_target: "📂 Cél mappa",
    auto_del_dups: "⚡ Auto. Duplikátum Törlés",
    delete_selected: "Kijelöltek törlése",
    select_all: "Mind",
    select_none: "Semmi",
    start: "INDÍTÁS",
    stop: "LEÁLLÍTÁS",
    result_list: "Eredménylista",
    live_log: "Részletes Élő Log",
    col_group: "Csoport / Fájlnév",
    col_path: "Teljes elérési út",
    col_status: "Állapot",
    waiting: "Várakozás...",
    stopped_by_user: "Művelet leállítva a felhasználó által.",
    finished: "Művelet befejezve.",
    finished_popup: "A művelet sikeresen befejeződött!",
    stopping: "[INFO] Leállítás kezdeményezve...",
    message: "Üzenet",
    error: "Hiba",
    ok: "OK",
    yes: "Igen",
    no: "Mégse",
    no_source: "Nincs forrás mappa!",
    no_target: "Nincs cél mappa!",
    same_src_tgt: "Forrás és cél nem lehet ugyanaz!",
    no_dups_in_list: "Nincs duplikátum a listában.",
    auto_del_confirm: "Minden csoportból a LEGRÉGEBBI marad meg, a többi LOMTÁRBA kerül.\n\nFolytatod?",
    manual_del_confirm: "Biztosan lomtárba teszed a(z) {} elemet?",
    deleted_n_files: "{} fájl törölve.",
    moved_to_trash_n: "[KÉSZ] {} fájl lomtárba helyezve.",
    search_hint: "🔎 Keresés...",
    open_in_explorer: "📁 Megnyitás",
    save_log: "💾 Log mentése",
    log_saved: "Log elmentve: {}",
    export_csv: "📄 CSV export",
    csv_saved: "CSV elmentve: {}",
    stats_line: "{} elem • {} kijelölve",
    name_mismatch: "A forrás mappa neve ({}) és a cél mappa neve ({}) eltér.\nTükör szinkronizálásnál ez általában elírást jelent.\n\nFolytatod?",
};

const EN: Strings = Strings {
    mode_compare: "Compare",
    mode_sync: "Mirror Sync",
    mode_dup: "Duplicate finder",
    recursive: "Subfolders (Recursive)",
    strict_hash: "Strict Hash (Slower)",
    rename_detect: "🔍 Rename detection",
    source: "SOURCE",
    target: "TARGET",
    target_unused: "TARGET: (not used in duplicate mode)",
    pick_source: "📂 Source folder",
    pick_target: "📂 Target folder",
    auto_del_dups: "⚡ Auto Delete Duplicates",
    delete_selected: "Delete selected",
    select_all: "All",
    select_none: "None",
    start: "START",
    stop: "STOP",
    result_list: "Results",
    live_log: "Detailed Live Log",
    col_group: "Group / File name",
    col_path: "Full path",
    col_status: "Status",
    waiting: "Waiting...",
    stopped_by_user: "Operation stopped by user.",
    finished: "Operation finished.",
    finished_popup: "Operation completed successfully!",
    stopping: "[INFO] Stop requested...",
    message: "Message",
    error: "Error",
    ok: "OK",
    yes: "Yes",
    no: "Cancel",
    no_source: "No source folder selected!",
    no_target: "No target folder selected!",
    same_src_tgt: "Source and target must be different!",
    no_dups_in_list: "No duplicates in the list.",
    auto_del_confirm: "The OLDEST file of each group is kept, the rest go to TRASH.\n\nContinue?",
    manual_del_confirm: "Move {} item(s) to trash?",
    deleted_n_files: "{} file(s) deleted.",
    moved_to_trash_n: "[DONE] {} file(s) moved to trash.",
    search_hint: "🔎 Search...",
    open_in_explorer: "📁 Open",
    save_log: "💾 Save log",
    log_saved: "Log saved: {}",
    export_csv: "📄 CSV export",
    csv_saved: "CSV saved: {}",
    stats_line: "{} items • {} selected",
    name_mismatch: "Source folder name ({}) and target folder name ({}) differ.\nIn Mirror Sync this usually means a typo.\n\nContinue?",
};

// ---------------------------------------------------------------------------
// Config mentés/betöltés
// ---------------------------------------------------------------------------

pub struct AppConfig {
    pub lang: Lang,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self { lang: Lang::Hu }
    }
}

fn exe_sibling_config() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .map(|d| d.join("syncpro.cfg"))
}

fn system_config_path() -> PathBuf {
    // 1. Windows %APPDATA%
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("SyncPro").join("syncpro.cfg");
    }
    // 2. XDG / HOME (Linux/macOS)
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("syncpro").join("syncpro.cfg");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".config")
            .join("syncpro")
            .join("syncpro.cfg");
    }
    // 3. fallback: exe mellé
    exe_sibling_config().unwrap_or_else(|| PathBuf::from("syncpro.cfg"))
}

fn config_path() -> PathBuf {
    // Portable mód: ha az exe mellett van syncpro.cfg, azt használjuk.
    if let Some(p) = exe_sibling_config() {
        if p.exists() {
            return p;
        }
    }
    system_config_path()
}

pub fn load_config() -> AppConfig {
    // Portable config (exe mellé) elsőbbséget élvez a rendszer-szintűvel szemben.
    let mut paths = Vec::new();
    paths.push(system_config_path());
    if let Some(p) = exe_sibling_config() {
        paths.push(p);
    }
    let mut cfg = AppConfig::default();
    for path in &paths {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "lang" {
                    cfg.lang = Lang::from_code(v);
                }
            }
        }
    }
    cfg
}

/// Csak a nyelvet mentjük — a mappaválasztásokat szándékosan nem.
pub fn save_config(lang: Lang) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let out = format!("# SyncPro config\nlang={}\n", lang.code());
    let _ = std::fs::write(&path, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_roundtrip() {
        assert_eq!(Lang::from_code("en"), Lang::En);
        assert_eq!(Lang::from_code("EN"), Lang::En);
        assert_eq!(Lang::from_code("hu"), Lang::Hu);
        assert_eq!(Lang::from_code("xx"), Lang::Hu);
        assert_eq!(Lang::En.toggle(), Lang::Hu);
        assert_eq!(Lang::Hu.toggle(), Lang::En);
    }
}
