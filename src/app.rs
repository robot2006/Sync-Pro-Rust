//! Az App — megfelel a Python `SyncPro` osztálynak.
//! Az egész UI-t immediate-mode-ban rendereljük minden frame-ben.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;

use egui::{Color32, FontFamily, FontId, RichText, Sense, Vec2};

use crate::events::{LogTag, ResultRow, UiEvent};
use crate::i18n::{self, Lang};
use crate::worker::{Mode, RunParams, Worker};

/// Egy log sor (szöveg + szín).
#[derive(Clone)]
struct LogLine {
    text: String,
    color: Color32,
}

/// A fa egy eleme.
#[derive(Clone)]
struct TreeItem {
    id: usize,
    is_group_header: bool,
    group_id: Option<String>,
    rel: String,
    path: String,
    info: String,
    /// Mappa-sor (TÖRÖLHETŐ MAPPA / HIÁNYZÓ MAPPA)? Ilyenkor 📁 ikon + dir-törlés.
    is_dir: bool,
}

impl TreeItem {
    fn is_dir_row(info: &str) -> bool {
        info.contains("MAPPA") || info.contains("DIR") || info.contains("FOLDER")
    }
}

/// Modalisan jóváhagyandó művelet.
#[derive(Clone, Copy)]
enum PendingAction {
    AutoDeleteDupsConfirm,
    ManualDeleteConfirm,
    /// Tükör sync indulna, de a két mappa neve eltér — felhasználó dönt.
    SyncNameMismatchConfirm,
}

/// Fájlmentés dialógus célja (async poll-hoz).
enum PendingSave {
    Log(Receiver<Option<PathBuf>>),
    Csv(Receiver<Option<PathBuf>>),
}

pub struct SyncProApp {
    source: Option<PathBuf>,
    target: Option<PathBuf>,
    mode_idx: usize,
    recursive: bool,
    strict: bool,
    rename_detect: bool,

    lang: Lang,

    stop: Arc<AtomicBool>,
    running: bool,

    rx: Receiver<UiEvent>,

    progress_frac: f32,
    status_text: String,

    // Bájt-alapú részletes progress (hashelés / másolás).
    detail_frac: f32,
    detail_text: String,
    detail_visible: bool,

    log: Vec<LogLine>,
    tree: Vec<TreeItem>,
    open_groups: HashSet<String>,
    selected: HashSet<usize>,

    modal: Option<(String, bool)>,
    pending_action: Option<PendingAction>,

    next_id: usize,

    // --- async dialógusok: NEM blokkoljuk az UI szálat (régi recv_timeout bug) ---
    pending_source_pick: Option<Receiver<Option<PathBuf>>>,
    pending_target_pick: Option<Receiver<Option<PathBuf>>>,
    pending_save: Option<PendingSave>,

    // --- lista UX ---
    search: String,
    // id -> tree index gyorstérkép az O(n²) find() helyett (nagy listáknál kritikus)
    id_index: HashMap<usize, usize>,
}

impl SyncProApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::theme::install(&cc.egui_ctx);
        let (_tx, rx) = mpsc::channel::<UiEvent>();
        let cfg = i18n::load_config();
        let s = cfg.lang.strings();
        Self {
            source: None,
            target: None,
            mode_idx: 0,
            recursive: true,
            strict: false,
            rename_detect: true,
            lang: cfg.lang,
            stop: Arc::new(AtomicBool::new(false)),
            running: false,
            rx,
            progress_frac: 0.0,
            status_text: s.waiting.to_string(),
            detail_frac: 0.0,
            detail_text: String::new(),
            detail_visible: false,
            log: Vec::new(),
            tree: Vec::new(),
            open_groups: HashSet::new(),
            selected: HashSet::new(),
            modal: None,
            pending_action: None,
            next_id: 0,
            pending_source_pick: None,
            pending_target_pick: None,
            pending_save: None,
            search: String::new(),
            id_index: HashMap::new(),
        }
    }

    fn t(&self) -> &'static crate::i18n::Strings {
        self.lang.strings()
    }

    fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        i18n::save_config(lang);
    }

    fn push_log(&mut self, text: String, color: Color32) {
        self.log.push(LogLine { text, color });
        // Korlátlan növekedés helyett csonkolunk (nagy syncnél memória-púp volt).
        if self.log.len() > MAX_LOG_STORE {
            let excess = self.log.len() - MAX_LOG_STORE;
            self.log.drain(0..excess);
        }
    }

    fn rebuild_index(&mut self) {
        self.id_index.clear();
        for (idx, t) in self.tree.iter().enumerate() {
            self.id_index.insert(t.id, idx);
        }
    }

    fn push_result(&mut self, row: ResultRow) {
        let id = self.next_id;
        self.next_id += 1;
        let is_dir = TreeItem::is_dir_row(&row.info);
        self.id_index.insert(id, self.tree.len());
        self.tree.push(TreeItem {
            id,
            is_group_header: row.group_label.is_some(),
            group_id: row.group_id.clone(),
            rel: row.rel,
            path: row.path,
            info: row.info,
            is_dir,
        });
    }

    /// Feldolgozza a worker-ből érkező eseményeket (frame elején).
    fn drain_events(&mut self, ctx: &egui::Context) {
        // Async mappa-dialógusok poll-ja (nem blokkol!).
        if let Some(rx) = self.pending_source_pick.take() {
            match rx.try_recv() {
                Ok(Some(p)) => {
                    self.source = Some(p);
                }
                Ok(None) => {}        // Cancel — nincs teendő
                Err(_) => self.pending_source_pick = Some(rx), // még nyitva
            }
        }
        if let Some(rx) = self.pending_target_pick.take() {
            match rx.try_recv() {
                Ok(Some(p)) => {
                    self.target = Some(p);
                }
                Ok(None) => {}
                Err(_) => self.pending_target_pick = Some(rx),
            }
        }
        if let Some(ps) = self.pending_save.take() {
            match ps {
                PendingSave::Log(rx) => match rx.try_recv() {
                    Ok(Some(p)) => self.write_log_to(&p),
                    Ok(None) => {}
                    Err(_) => self.pending_save = Some(PendingSave::Log(rx)),
                },
                PendingSave::Csv(rx) => match rx.try_recv() {
                    Ok(Some(p)) => self.write_csv_to(&p),
                    Ok(None) => {}
                    Err(_) => self.pending_save = Some(PendingSave::Csv(rx)),
                },
            }
        }

        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                UiEvent::Log { text, tag } => {
                    let color = egui_color_for_tag(tag);
                    self.push_log(text, color);
                }
                UiEvent::Progress {
                    current,
                    total,
                    phase,
                } => {
                    // f64-tal számolunk (f32 nagy darabszámnál pontatlan).
                    let pct = if total > 0 {
                        current as f64 / total as f64
                    } else {
                        0.0
                    };
                    self.progress_frac = pct.clamp(0.0, 1.0) as f32;
                    self.status_text = format!(
                        "{} [{}/{}] ({:.1}%)",
                        phase,
                        current,
                        total,
                        pct * 100.0
                    );
                }
                UiEvent::ProgressBytes {
                    bytes_done,
                    bytes_total,
                    phase,
                    file,
                    speed_bps,
                    eta_secs,
                } => {
                    self.detail_visible = true;
                    let pct = if bytes_total > 0 {
                        bytes_done as f64 / bytes_total as f64
                    } else {
                        0.0
                    };
                    self.detail_frac = pct.clamp(0.0, 1.0) as f32;
                    let mut t = format!("{phase}:");
                    if let Some(f) = &file {
                        t.push(' ');
                        t.push_str(f);
                    }
                    t.push_str(&format!(
                        " — {:.1}% ({}/{})",
                        pct * 100.0,
                        format_bytes(bytes_done),
                        format_bytes(bytes_total)
                    ));
                    if speed_bps > 0 {
                        t.push_str(&format!(" • {}", format_speed(speed_bps)));
                        if let Some(eta) = eta_secs {
                            t.push_str(&format!(" • ETA {}", format_eta(eta)));
                        }
                    }
                    self.detail_text = t;
                }
                UiEvent::AddResult(row) => self.push_result(row),
                UiEvent::ClearResults => {
                    self.tree.clear();
                    self.id_index.clear();
                }
                UiEvent::ClearLog => self.log.clear(),
                UiEvent::ProgressDone => {
                    self.progress_frac = 1.0;
                    self.detail_frac = 1.0;
                }
                UiEvent::Status(s) => {
                    // Worker semleges szentineljei → aktuális nyelv.
                    self.status_text = match s.as_str() {
                        "STOPPED" => self.t().stopped_by_user.to_string(),
                        "DONE" => self.t().finished.to_string(),
                        other => other.to_string(),
                    };
                }
                UiEvent::RunFinished => self.running = false,
                UiEvent::DoneInfo(s) => {
                    let msg = if s == "DONE" {
                        self.t().finished_popup.to_string()
                    } else {
                        s
                    };
                    self.modal = Some((msg, false));
                }
                UiEvent::ErrorBox(s) => self.modal = Some((s, true)),
            }
        }

        // Ha a worker fut VAGY dialógusra várunk, kérjünk repaintet.
        if self.running
            || self.pending_source_pick.is_some()
            || self.pending_target_pick.is_some()
            || self.pending_save.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
    }

    /// Új futtatás indítása — validálja a bemeneteket, tükör módban a
    /// mappanevek eltérésére is rákérdez, majd elindít egy szálat.
    fn start(&mut self) {
        let mode = mode_from_idx(self.mode_idx);

        if self.source.is_none() {
            self.modal = Some((self.t().no_source.to_string(), true));
            return;
        }
        if mode != Mode::Dup && self.target.is_none() {
            self.modal = Some((self.t().no_target.to_string(), true));
            return;
        }
        if mode != Mode::Dup {
            let s = self.source.as_ref().unwrap();
            let t = self.target.as_ref().unwrap();
            if crate::fsutil::same_path(s, t) {
                self.modal = Some((self.t().same_src_tgt.to_string(), true));
                return;
            }
            // Tükör sync: eltérő mappanevekre figyelmeztetünk (Igen/Nem).
            if mode == Mode::Sync {
                if let (Some(sn), Some(tn)) = (folder_name(s), folder_name(t)) {
                    if !names_equal(sn, tn) {
                        let msg = self
                            .t()
                            .name_mismatch
                            .replacen("{}", sn, 1)
                            .replacen("{}", tn, 1);
                        self.modal = Some((msg, false));
                        self.pending_action = Some(PendingAction::SyncNameMismatchConfirm);
                        return;
                    }
                }
            }
        }

        self.launch();
    }

    /// Tényleges indítás (validáció + jóváhagyások után).
    fn launch(&mut self) {
        let mode = mode_from_idx(self.mode_idx);
        let (tx, rx) = mpsc::channel::<UiEvent>();
        self.rx = rx;

        self.tree.clear();
        self.id_index.clear();
        self.log.clear();
        self.selected.clear();
        self.open_groups.clear();
        self.progress_frac = 0.0;
        self.detail_frac = 0.0;
        self.detail_text = String::new();
        self.detail_visible = false;

        self.stop = Arc::new(AtomicBool::new(false));
        self.running = true;

        let params = RunParams {
            source: self.source.clone().unwrap(),
            target: self.target.clone(),
            mode,
            recursive: self.recursive,
            strict: self.strict,
            rename_detect: self.rename_detect,
            lang: self.lang,
        };

        let worker = Worker {
            tx,
            stop: self.stop.clone(),
        };
        thread::spawn(move || worker.run(params));
    }

    fn stop_process(&mut self) {
        if !self.stop.load(Ordering::Relaxed) {
            self.stop.store(true, Ordering::Relaxed);
            self.push_log(
                self.t().stopping.to_string(),
                egui_color_for_tag(LogTag::Warning),
            );
        }
    }

    /// Mappa választás ASZINKRON (külön szál + poll) — a régi `recv_timeout`
    /// az UI szálat fagyasztotta amíg a dialógus nyitva volt.
    fn pick_folder(&mut self, is_source: bool) {
        let (tx, rx) = mpsc::channel::<Option<PathBuf>>();
        thread::spawn(move || {
            let picked = rfd::FileDialog::new().pick_folder();
            let _ = tx.send(picked);
        });
        if is_source {
            self.pending_source_pick = Some(rx);
        } else {
            self.pending_target_pick = Some(rx);
        }
    }

    fn request_save_log(&mut self) {
        let (tx, rx) = mpsc::channel::<Option<PathBuf>>();
        thread::spawn(move || {
            let p = rfd::FileDialog::new()
                .set_file_name("syncpro_log.txt")
                .add_filter("Text", &["txt", "log"])
                .save_file();
            let _ = tx.send(p);
        });
        self.pending_save = Some(PendingSave::Log(rx));
    }

    fn request_export_csv(&mut self) {
        let (tx, rx) = mpsc::channel::<Option<PathBuf>>();
        thread::spawn(move || {
            let p = rfd::FileDialog::new()
                .set_file_name("syncpro_results.csv")
                .add_filter("CSV", &["csv"])
                .save_file();
            let _ = tx.send(p);
        });
        self.pending_save = Some(PendingSave::Csv(rx));
    }

    fn write_log_to(&mut self, path: &PathBuf) {
        let mut out = String::new();
        for l in &self.log {
            out.push_str(&l.text);
            out.push('\n');
        }
        match std::fs::write(path, out) {
            Ok(_) => {
                let msg = self
                    .t()
                    .log_saved
                    .replace("{}", &path.to_string_lossy());
                self.push_log(msg, egui_color_for_tag(LogTag::Success));
            }
            Err(e) => self.modal = Some((format!("{e}"), true)),
        }
    }

    fn write_csv_to(&mut self, path: &PathBuf) {
        let mut out = String::from("name;path;status\n");
        for t in &self.tree {
            if t.is_group_header {
                continue;
            }
            out.push_str(&format!(
                "{};{};{}\n",
                csv_esc(&t.rel),
                csv_esc(&t.path),
                csv_esc(&t.info)
            ));
        }
        match std::fs::write(path, out) {
            Ok(_) => {
                let msg = self
                    .t()
                    .csv_saved
                    .replace("{}", &path.to_string_lossy());
                self.push_log(msg, egui_color_for_tag(LogTag::Success));
            }
            Err(e) => self.modal = Some((format!("{e}"), true)),
        }
    }

    /// Kijelölt sor megnyitása Explorerben / fájlkezelőben.
    fn open_selected_in_explorer(&self) {
        let mut target: Option<String> = None;
        for t in &self.tree {
            if !t.is_group_header && self.selected.contains(&t.id) && !t.path.is_empty() {
                target = Some(t.path.clone());
                break;
            }
        }
        let Some(p) = target else { return };
        #[cfg(windows)]
        {
            // /select, <path> kijelöli a fájlt; mappára sima open.
            let path = std::path::Path::new(&p);
            if path.is_file() {
                let _ = std::process::Command::new("explorer")
                    .arg("/select,")
                    .arg(&p)
                    .spawn();
            } else {
                let dir = if path.is_dir() {
                    p
                } else {
                    path.parent()
                        .map(|x| x.to_string_lossy().into_owned())
                        .unwrap_or(p)
                };
                let _ = std::process::Command::new("explorer").arg(dir).spawn();
            }
        }
        #[cfg(not(windows))]
        {
            let dir = std::path::Path::new(&p);
            let dir = if dir.is_dir() {
                dir.to_path_buf()
            } else {
                dir.parent().map(|x| x.to_path_buf()).unwrap_or_default()
            };
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        }
    }

    fn auto_delete_dups(&mut self) {
        if mode_from_idx(self.mode_idx) != Mode::Dup {
            return;
        }
        if self.tree.is_empty() {
            self.modal = Some((self.t().no_dups_in_list.to_string(), false));
            return;
        }
        self.modal = Some((self.t().auto_del_confirm.to_string(), false));
        self.pending_action = Some(PendingAction::AutoDeleteDupsConfirm);
    }

    fn manual_delete(&mut self) {
        let leaves: Vec<usize> = self
            .tree
            .iter()
            .filter(|t| !t.is_group_header && self.selected.contains(&t.id))
            .map(|t| t.id)
            .collect();
        if leaves.is_empty() {
            return;
        }
        self.modal = Some((
            self.t().manual_del_confirm.replace("{}", &leaves.len().to_string()),
            false,
        ));
        self.pending_action = Some(PendingAction::ManualDeleteConfirm);
    }

    fn run_auto_delete(&mut self) {
        // group_id -> levél indexek (pozíció, nem id-keresés → O(n)).
        let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
        let mut group_order: Vec<String> = Vec::new();
        for (idx, t) in self.tree.iter().enumerate() {
            if let Some(gid) = &t.group_id {
                if !t.is_group_header {
                    if !groups.contains_key(gid) {
                        group_order.push(gid.clone());
                    }
                    groups.entry(gid.clone()).or_default().push(idx);
                }
            }
        }

        let mut deleted_total = 0usize;
        let mut to_remove: HashSet<usize> = HashSet::new();

        for gid in &group_order {
            let idxs = &groups[gid];
            if idxs.len() > 1 {
                // Megtartandó: legkisebb (ctime|mtime, path_len) kulcs.
                let mut best: Option<(usize, (f64, usize))> = None;
                for &idx in idxs {
                    let item = &self.tree[idx];
                    let path = std::path::Path::new(&item.path);
                    let ctime = if crate::fsutil::exists(path) {
                        crate::fsutil::getctime(path)
                    } else {
                        None
                    };
                    let key = (ctime.unwrap_or(f64::INFINITY), item.path.len());
                    match best {
                        None => best = Some((item.id, key)),
                        Some((_, bk)) if key < bk => best = Some((item.id, key)),
                        _ => {}
                    }
                }
                let keep_id = best.map(|(id, _)| id);
                for &idx in idxs {
                    let id = self.tree[idx].id;
                    if Some(id) == keep_id {
                        continue;
                    }
                    if self.delete_one(id) {
                        to_remove.insert(id);
                        deleted_total += 1;
                    }
                }
            }
        }

        self.tree.retain(|t| !to_remove.contains(&t.id));
        for r in &to_remove {
            self.selected.remove(r);
        }
        self.prune_empty_headers();
        self.rebuild_index();
        self.push_log(
            self.t().moved_to_trash_n.replace("{}", &deleted_total.to_string()),
            egui_color_for_tag(LogTag::Success),
        );
        self.modal = Some((
            self.t().deleted_n_files.replace("{}", &deleted_total.to_string()),
            false,
        ));
    }

    fn run_manual_delete(&mut self) {
        let leaves: Vec<usize> = self
            .tree
            .iter()
            .filter(|t| !t.is_group_header && self.selected.contains(&t.id))
            .map(|t| t.id)
            .collect();
        let mut to_remove: HashSet<usize> = HashSet::new();
        for id in &leaves {
            if self.delete_one(*id) {
                to_remove.insert(*id);
            }
        }
        self.tree.retain(|t| !to_remove.contains(&t.id));
        for r in &to_remove {
            self.selected.remove(r);
        }
        self.prune_empty_headers();
        self.rebuild_index();
    }

    /// Kiürült dup-header-ek takarítása törlés után.
    fn prune_empty_headers(&mut self) {
        let live_groups: HashSet<String> = self
            .tree
            .iter()
            .filter(|t| !t.is_group_header)
            .filter_map(|t| t.group_id.clone())
            .collect();
        self.tree.retain(|t| {
            if t.is_group_header {
                if let Some(gid) = &t.group_id {
                    return live_groups.contains(gid);
                }
            }
            true
        });
    }

    /// Egy levél lomtárba helyezése (vagy force-remove fallback). True, ha sikerült.
    /// Fájlt ÉS mappát is tud (régen a mappa-sorokra `remove_file`-t hívott → mindig hiba).
    fn delete_one(&mut self, id: usize) -> bool {
        let item = match self.id_index.get(&id).and_then(|&i| self.tree.get(i)) {
            Some(i) => i.clone(),
            None => return false,
        };
        let path = std::path::Path::new(&item.path);
        // trash hibaüzenetét már nem nyeljük el — logba kerül.
        let (ok, log_text) = match trash::delete(path) {
            Ok(_) => (true, format!("[DEL] {}", item.path)),
            Err(te) => {
                let fb = if item.is_dir || path.is_dir() {
                    crate::fsutil::remove_any_force(path)
                } else {
                    crate::fsutil::remove_force(path)
                };
                match fb {
                    Ok(_) => (true, format!("[DEL] {} (force)", item.path)),
                    Err(_) => (
                        false,
                        format!("[HIBA] {}: törlés sikertelen ({te})", item.path),
                    ),
                }
            }
        };
        let color = if ok {
            egui_color_for_tag(LogTag::Warning)
        } else {
            egui_color_for_tag(LogTag::Error)
        };
        self.push_log(log_text, color);
        ok
    }

    fn on_mode_changed(&mut self) {
        if mode_from_idx(self.mode_idx) == Mode::Dup {
            self.target = None;
        }
        self.tree.clear();
        self.id_index.clear();
        self.log.clear();
        self.selected.clear();
        self.search.clear();
    }

    fn select_all_visible(&mut self) {
        let q = self.search.to_lowercase();
        for t in &self.tree {
            if t.is_group_header {
                continue;
            }
            if q.is_empty()
                || t.rel.to_lowercase().contains(&q)
                || t.path.to_lowercase().contains(&q)
            {
                self.selected.insert(t.id);
            }
        }
    }
}

// =====================================================================
//  UI renderelés
// =====================================================================
impl SyncProApp {
    fn render_ui(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
        let s = self.t();

        // ---- Címsor + nyelvváltó ----
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("SYNC PRO")
                    .font(FontId::new(36.0, FontFamily::Name("Orbitron".into())))
                    .color(crate::theme::PRIMARY)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(self.lang.button_label()).clicked() {
                    let next = self.lang.toggle();
                    self.set_lang(next);
                }
            });
        });
        ui.add_space(8.0);

        // ---- Beállítások frame ----
        let modes = [s.mode_compare, s.mode_sync, s.mode_dup];
        egui::Frame::group(ui.style())
            .fill(crate::theme::PANEL_LIGHT.linear_multiply(0.5))
            .stroke(egui::Stroke::new(1.0_f32, crate::theme::INFO))
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (i, label) in modes.iter().enumerate() {
                        let selected = self.mode_idx == i;
                        let txt = RichText::new(*label).color(if selected {
                            Color32::BLACK
                        } else {
                            crate::theme::TEXT
                        });
                        if ui.add(egui::Button::selectable(selected, txt)).clicked() {
                            self.mode_idx = i;
                            self.on_mode_changed();
                        }
                    }
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let mode = mode_from_idx(self.mode_idx);
                            if mode != Mode::Dup {
                                ui.checkbox(&mut self.rename_detect, s.rename_detect);
                                ui.checkbox(&mut self.strict, s.strict_hash);
                            }
                            ui.checkbox(&mut self.recursive, s.recursive);
                        },
                    );
                });
            });

        ui.add_space(6.0);

        // ---- Forrás / Cél címkék ----
        let src_text = format!(
            "{}: {}",
            s.source,
            self.source
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "—".to_string())
        );
        ui.label(
            RichText::new(&src_text)
                .font(FontId::new(14.0, FontFamily::Monospace))
                .color(crate::theme::SUCCESS)
                .strong(),
        );
        let tgt_text = if mode_from_idx(self.mode_idx) == Mode::Dup {
            s.target_unused.to_string()
        } else {
            format!(
                "{}: {}",
                s.target,
                self.target
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "—".to_string())
            )
        };
        ui.label(
            RichText::new(&tgt_text)
                .font(FontId::new(14.0, FontFamily::Monospace))
                .color(crate::theme::DANGER)
                .strong(),
        );

        ui.add_space(4.0);

        // ---- Mappa-választó gombok (fix szélességgel, matekkal középre) ----
        // Az egui beágyazott horizontal sora mindig teljes szélességű, ezért
        // a top_down(Center) nem tolná be őket — oldalsó távtartóval igazítunk.
        ui.horizontal(|ui| {
            let picking =
                self.pending_source_pick.is_some() || self.pending_target_pick.is_some();
            let gap = ui.spacing().item_spacing.x;
            let total = 2.0 * FOLDER_BTN_W + gap;
            let side = ((ui.available_width() - total) / 2.0).max(0.0);
            ui.add_space(side);
            ui.add_enabled_ui(!picking, |ui| {
                if ui
                    .add_sized([FOLDER_BTN_W, FOLDER_BTN_H], egui::Button::new(s.pick_source))
                    .clicked()
                {
                    self.pick_folder(true);
                }
            });
            let tgt_enabled = mode_from_idx(self.mode_idx) != Mode::Dup && !picking;
            ui.add_enabled_ui(tgt_enabled, |ui| {
                if ui
                    .add_sized([FOLDER_BTN_W, FOLDER_BTN_H], egui::Button::new(s.pick_target))
                    .clicked()
                {
                    self.pick_folder(false);
                }
            });
        });

        ui.add_space(4.0);

        // ---- INDÍTÁS / LEÁLLÍTÁS (bal) + törlés gombok (jobb) ----
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!self.running, |ui| {
                if ui
                    .button(
                        RichText::new(s.start)
                            .font(FontId::proportional(14.0))
                            .color(Color32::WHITE)
                            .strong(),
                    )
                    .clicked()
                {
                    self.start();
                }
            });
            ui.add_enabled_ui(self.running, |ui| {
                if ui.button(RichText::new(s.stop).color(Color32::WHITE)).clicked() {
                    self.stop_process();
                }
            });
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if mode_from_idx(self.mode_idx) == Mode::Dup {
                        if ui
                            .button(RichText::new(s.auto_del_dups).color(Color32::WHITE))
                            .clicked()
                        {
                            self.auto_delete_dups();
                        }
                    }
                    if ui
                        .button(RichText::new(s.delete_selected).color(Color32::WHITE))
                        .clicked()
                    {
                        self.manual_delete();
                    }
                },
            );
        });

        ui.add_space(4.0);

        // ---- Állapotsor + progress bar ----
        ui.label(
            RichText::new(&self.status_text)
                .font(FontId::new(13.0, FontFamily::Proportional))
                .color(crate::theme::TEXT),
        );
        let bar = egui::ProgressBar::new(self.progress_frac)
            .fill(crate::theme::SUCCESS)
            .desired_width(ui.available_width());
        ui.add(bar);

        // Bájt-alapú részletes progress (hashelés / másolás), ha van.
        if self.detail_visible {
            ui.add_space(2.0);
            ui.label(
                RichText::new(&self.detail_text)
                    .font(FontId::new(13.0, FontFamily::Monospace))
                    .color(crate::theme::INFO),
            );
            let dbar = egui::ProgressBar::new(self.detail_frac)
                .fill(crate::theme::INFO)
                .desired_width(ui.available_width());
            ui.add(dbar);
        }

        ui.add_space(4.0);

        // ---- Eredménylista + Log magasságának kiszámítása ----
        let avail = ui.available_height();
        let (result_h, log_h) = split_list_log_height(avail);
        let full_w = ui.available_width();

        let cursor_y = ui.cursor().min.y;
        let list_top = cursor_y;
        let list_bot = cursor_y + result_h;
        let log_top = list_bot + 4.0;
        let log_bot = log_top + log_h;

        let pointer = ui.input(|i| i.pointer.hover_pos());
        let wheel = ui.input(|i| i.smooth_scroll_delta);
        ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);

        let list_has_wheel = pointer
            .map(|p| p.y >= list_top && p.y <= list_bot)
            .unwrap_or(false);
        let log_has_wheel = pointer
            .map(|p| p.y >= log_top && p.y <= log_bot)
            .unwrap_or(false);

        // ---- Eredménylista (fa) ----
        ui.allocate_ui_with_layout(
            Vec2::new(full_w, result_h),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                if list_has_wheel {
                    ui.input_mut(|i| i.smooth_scroll_delta = wheel);
                }
                ui.set_min_width(ui.available_width());
                egui::Frame::group(ui.style())
                    .stroke(egui::Stroke::new(1.0_f32, crate::theme::PRIMARY))
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(s.result_list)
                                    .font(FontId::new(15.0, FontFamily::Proportional))
                                    .color(crate::theme::PRIMARY)
                                    .strong(),
                            );
                            // Statisztika: "N elem • M kijelölve" — csak ASCII,
                            // mert a ✓ pipa az Orbitron/default fontban kocka.
                            let stat = s
                                .stats_line
                                .replacen("{}", &self.tree.len().to_string(), 1)
                                .replacen("{}", &self.selected.len().to_string(), 1);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(stat)
                                            .font(FontId::new(12.0, FontFamily::Monospace))
                                            .color(crate::theme::TEXT_DIM),
                                    );
                                },
                            );
                        });
                        // Kereső + select all/none + open + save + csv
                        ui.horizontal(|ui| {
                            ui.label(s.search_hint);
                            ui.text_edit_singleline(&mut self.search);
                            if ui.small_button(s.select_all).clicked() {
                                self.select_all_visible();
                            }
                            if ui.small_button(s.select_none).clicked() {
                                self.selected.clear();
                            }
                            if ui.small_button(s.open_in_explorer).clicked() {
                                self.open_selected_in_explorer();
                            }
                            if ui.small_button(s.save_log).clicked() {
                                self.request_save_log();
                            }
                            if ui.small_button(s.export_csv).clicked() {
                                self.request_export_csv();
                            }
                        });
                        egui::Grid::new("tree_header").num_columns(3).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(RichText::new(s.col_group).strong());
                            ui.label(RichText::new(s.col_path).strong());
                            ui.label(RichText::new(s.col_status).strong());
                            ui.end_row();
                        });
                        ui.separator();

                        egui::ScrollArea::both()
                            .id_salt("result_list_scroll")
                            .max_height(ui.available_height())
                            .min_scrolled_height(ui.available_height())
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                self.render_tree_items(ui);
                            });
                    });
            },
        );

        ui.add_space(4.0);

        // ---- Élő log ----
        ui.allocate_ui_with_layout(
            Vec2::new(full_w, log_h),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                if log_has_wheel {
                    ui.input_mut(|i| i.smooth_scroll_delta = wheel);
                }
                ui.set_min_width(ui.available_width());
                egui::Frame::group(ui.style())
                    .fill(crate::theme::BG)
                    .stroke(egui::Stroke::new(1.0_f32, Color32::from_gray(60)))
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(s.live_log)
                                .font(FontId::new(15.0, FontFamily::Proportional))
                                .color(crate::theme::TEXT_DIM)
                                .strong(),
                        );
                        egui::ScrollArea::vertical()
                            .id_salt("live_log_scroll")
                            .max_height(ui.available_height())
                            .min_scrolled_height(ui.available_height())
                            .auto_shrink([false, false])
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let start = self.log.len().saturating_sub(MAX_LOG_LINES);
                                for line in &self.log[start..] {
                                    ui.label(
                                        RichText::new(&line.text)
                                            .font(FontId::new(13.0, FontFamily::Monospace))
                                            .color(line.color),
                                    );
                                }
                            });
                    });
            },
        );

        ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    }

    fn render_modal(&mut self, ctx: &egui::Context) {
        let (text, is_error) = match &self.modal {
            Some(m) => m.clone(),
            None => return,
        };
        let s = self.t();
        let title = if is_error { s.error } else { s.message };
        let mut close = false;
        let mut confirmed = false;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                for line in text.split('\n') {
                    ui.label(line);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let has_confirm = self.pending_action.is_some();
                    if has_confirm {
                        if ui.button(s.yes).clicked() {
                            confirmed = true;
                            close = true;
                        }
                        if ui.button(s.no).clicked() {
                            close = true;
                        }
                    } else if ui.button(s.ok).clicked() {
                        close = true;
                    }
                });
            });

        if confirmed {
            match self.pending_action.take() {
                Some(PendingAction::AutoDeleteDupsConfirm) => self.run_auto_delete(),
                Some(PendingAction::ManualDeleteConfirm) => self.run_manual_delete(),
                Some(PendingAction::SyncNameMismatchConfirm) => self.launch(),
                None => {}
            }
        } else if close {
            self.pending_action = None;
        }
        if close {
            self.modal = None;
        }
    }

    /// Keresővel szűrt fa-render — index-térképpel, `find()` nélkül (O(n)).
    fn render_tree_items(&mut self, ui: &mut egui::Ui) {
        let mode = mode_from_idx(self.mode_idx);
        let q = self.search.trim().to_lowercase();
        let matches = |t: &TreeItem| -> bool {
            q.is_empty()
                || t.rel.to_lowercase().contains(&q)
                || t.path.to_lowercase().contains(&q)
                || t.info.to_lowercase().contains(&q)
        };

        if mode == Mode::Dup {
            // group_id -> levél-pozíciók (index, nem id-lookup).
            let mut order: Vec<String> = Vec::new();
            let mut children: HashMap<String, Vec<usize>> = HashMap::new();
            let mut headers: HashMap<String, usize> = HashMap::new();
            for (idx, t) in self.tree.iter().enumerate() {
                if t.is_group_header {
                    if let Some(gid) = &t.group_id {
                        if !headers.contains_key(gid) {
                            order.push(gid.clone());
                        }
                        headers.insert(gid.clone(), idx);
                    }
                } else if let Some(gid) = &t.group_id {
                    if !children.contains_key(gid) && !headers.contains_key(gid) {
                        order.push(gid.clone());
                    }
                    children.entry(gid.clone()).or_default().push(idx);
                }
            }
            order.sort();
            // Azonos header-sorrend + rendezett gyerekek.
            let avail = ui.available_width();
            for gid in order {
                // Szűrés: ha a header sem és egyik gyereke sem talál, ugorjuk.
                let h_idx = headers.get(&gid).copied();
                let kids = children.get(&gid).cloned().unwrap_or_default();
                let any_match = h_idx
                    .and_then(|i| self.tree.get(i))
                    .map(matches)
                    .unwrap_or(false)
                    || kids.iter().any(|&i| matches(&self.tree[i]));
                if !any_match {
                    continue;
                }
                if let Some(hi) = h_idx {
                    let (rel, open) = {
                        let h = &self.tree[hi];
                        (h.rel.clone(), self.open_groups.contains(&gid))
                    };
                    ui.horizontal(|ui| {
                        ui.set_min_width(avail);
                        let arrow = if open { "▼" } else { "▶" };
                        let resp = ui.add(
                            egui::Label::new(
                                RichText::new(format!("{arrow} {}", rel))
                                    .color(crate::theme::INFO)
                                    .strong(),
                            )
                            .sense(Sense::click()),
                        );
                        if resp.clicked() {
                            if open {
                                self.open_groups.remove(&gid);
                            } else {
                                self.open_groups.insert(gid.clone());
                            }
                        }
                    });
                    if open {
                        ui.indent(format!("grp_{gid}"), |ui| {
                            for ci in kids {
                                if matches(&self.tree[ci]) {
                                    let id = self.tree[ci].id;
                                    self.render_leaf_row(ui, id);
                                }
                            }
                        });
                    }
                } else {
                    for ci in kids {
                        if matches(&self.tree[ci]) {
                            let id = self.tree[ci].id;
                            self.render_leaf_row(ui, id);
                        }
                    }
                }
            }
        } else {
            // Egyenes lista — pozíció szerint, find() nélkül.
            let ids: Vec<usize> = self
                .tree
                .iter()
                .filter(|t| matches(t))
                .map(|t| t.id)
                .collect();
            for id in ids {
                self.render_leaf_row(ui, id);
            }
        }
    }

    fn render_leaf_row(&mut self, ui: &mut egui::Ui, id: usize) {
        let idx = match self.id_index.get(&id).copied() {
            Some(i) => i,
            None => return,
        };
        let item = match self.tree.get(idx).cloned() {
            Some(i) => i,
            None => return,
        };
        let is_sel = self.selected.contains(&id);
        let row_bg = if is_sel {
            crate::theme::INFO.linear_multiply(0.25)
        } else {
            crate::theme::PANEL_LIGHT.linear_multiply(0.3)
        };
        let icon = if item.is_dir {
            "📁"
        } else if item.is_group_header {
            "📦"
        } else {
            "📄"
        };
        egui::Frame::NONE
            .fill(row_bg)
            .inner_margin(Vec2::new(6.0, 2.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let resp = ui.horizontal(|ui| {
                    let mut checked = is_sel;
                    if ui.checkbox(&mut checked, "").changed() {
                        if checked {
                            self.selected.insert(id);
                        } else {
                            self.selected.remove(&id);
                        }
                    }
                    ui.label(
                        RichText::new(format!("{icon} {}", item.rel))
                            .color(crate::theme::TEXT)
                            .font(FontId::new(14.0, FontFamily::Proportional)),
                    );
                });
                // Dupla-klikk a soron → megnyitás Explorerben.
                if resp.response.double_clicked() {
                    self.selected.insert(id);
                    self.open_selected_in_explorer();
                }
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&item.path)
                            .color(crate::theme::TEXT_DIM)
                            .font(FontId::new(12.0, FontFamily::Monospace)),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(&item.info)
                                    .color(info_color(&item.info))
                                    .strong()
                                    .font(FontId::new(13.0, FontFamily::Proportional)),
                            );
                        },
                    );
                });
            });
        ui.add_space(1.0);
    }
}

/// Maximum hány log sort megjelenítünk (teljesítmény: immediate-mode).
const MAX_LOG_LINES: usize = 2000;
/// Maximum hány log sort TÁROLUNK (memória-védelem; a kijelzés úgyis 2000).
const MAX_LOG_STORE: usize = 10_000;

/// Oldalsó margó (pixel) a teljes UI körül — bal és jobb oldalon is.
const SIDE_MARGIN: i8 = 24;

/// Mappaválasztó gombok fix mérete — így lehet pontosan középre tenni őket,
/// és HU/EN szöveggel is egyformán néznek ki.
const FOLDER_BTN_W: f32 = 240.0;
const FOLDER_BTN_H: f32 = 30.0;

/// Minimális magasságok (pixel) a lista/log scroll area-khoz.
const RESULT_LIST_MIN_H: f32 = 160.0;
const LOG_AREA_MIN_H: f32 = 110.0;

fn info_color(info: &str) -> Color32 {
    // A "… MAPPA" változatokat is színezzük (régen szürke maradt).
    if info.contains("MAPPA") || info.contains("FOLDER") || info.contains("DIR") {
        if info.contains("TÖRÖLHETŐ") || info.contains("DELETE") {
            return crate::theme::WARNING;
        }
        return crate::theme::SUCCESS;
    }
    match info {
        "HIÁNYZIK" | "MISSING" | "ELTÉR" | "DIFFERS" | "TÖRÖLHETŐ" | "TO DELETE"
        | "ÁTNEVEZENDŐ" | "TO RENAME" | "DUPLIKÁTUM" | "DUPLICATE" => crate::theme::WARNING,
        "MÁSOLVA" | "COPIED" | "FRISSÍTVE" | "UPDATED" | "ÁTNEVEZVE" | "RENAMED" => {
            crate::theme::SUCCESS
        }
        "TÖRÖLVE" | "DELETED" | "HIBA" | "ERROR" => crate::theme::DANGER,
        _ => crate::theme::TEXT,
    }
}

/// Felosztja a lista és a log közti rendelkezésre álló függőleges helyet.
fn split_list_log_height(avail: f32) -> (f32, f32) {
    let gap = 4.0;
    let overhead = 12.0;
    let usable = (avail - gap - 2.0 * overhead).max(0.0);

    let mut list = (usable * 0.63).floor();
    let mut log = (usable * 0.37).floor();

    if list < RESULT_LIST_MIN_H {
        list = RESULT_LIST_MIN_H;
        log = (avail - gap - overhead - list).max(LOG_AREA_MIN_H);
    }
    if log < LOG_AREA_MIN_H {
        log = LOG_AREA_MIN_H;
    }
    (list, log)
}

fn egui_color_for_tag(tag: LogTag) -> Color32 {
    Color32::from_hex(tag.color()).unwrap_or(crate::theme::TEXT)
}

/// Bájtok emberi olvasású formátumúra (B / KB / MB / GB / TB).
fn format_bytes(b: u64) -> String {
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

/// Sebesség (bájt/mp) formátumúra, pl. "1.2 GB/s".
fn format_speed(bps: u64) -> String {
    format!("{}/s", format_bytes(bps))
}

/// Hátralévő idő másodpercből MM:SS formátumba.
fn format_eta(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{:02}:{:02}", m, s)
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn csv_esc(s: &str) -> String {
    if s.contains([';', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn mode_from_idx(i: usize) -> Mode {
    match i {
        0 => Mode::Compare,
        1 => Mode::Sync,
        _ => Mode::Dup,
    }
}

/// Mappa saját neve (pl. `C:\Foto\Nyaralas` → `Nyaralas`).
fn folder_name(p: &PathBuf) -> Option<&str> {
    p.file_name().and_then(|n| n.to_str())
}

/// Mappanév-összehasonlítás: Windows-on kisbetűsen (case-insensitive FS).
fn names_equal(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.to_lowercase() == b.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

impl eframe::App for SyncProApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_events(&ctx);

        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: SIDE_MARGIN,
                right: SIDE_MARGIN,
                top: 4,
                bottom: 8,
            })
            .show(ui, |ui| {
                self.render_ui(ui);
            });

        self.render_modal(&ctx);
    }
}
