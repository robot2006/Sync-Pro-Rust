//! UI események — a Python `ui_queue` (`queue.Queue`) megfelelője.
//! A worker szál ezeket küldi, az UI szál frame-enként üríti a csatornát.

/// Log szín ("tag") — megegyezik a Python tag_config színekkel.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogTag {
    Info,
    Hash,
    Success,
    Warning,
    Error,
    Op,
    Rename,
}

impl LogTag {
    /// Hex szín — pontosan a Python `_configure_log_tags` színei.
    pub fn color(self) -> &'static str {
        match self {
            LogTag::Info => "#00ffaa",
            LogTag::Hash => "#888888",
            LogTag::Success => "#00ff00",
            LogTag::Warning => "#ffff00",
            LogTag::Error => "#ff4444",
            LogTag::Op => "#ff00ff",
            LogTag::Rename => "#00cfff",
        }
    }
}

/// Eredményfa egy eleme.
#[derive(Clone)]
pub struct ResultRow {
    /// Duplikátum módban: None a levélnél; Some(csoport címe) a csoport-fejnél.
    /// Compare/sync módban: mindig levél (None = nincs szülő).
    pub group_label: Option<String>,
    pub rel: String,      // #0 oszlop: csoportnév vagy rel út
    pub path: String,     // path oszlop
    pub info: String,     // info oszlop (állapot)
    /// Duplikátum módban a csoport azonosítója (hash prefix), hogy az UI
    /// össze tudja gyűjteni a gyermekeket egy CollapsingHeader alá.
    pub group_id: Option<String>,
}

#[allow(dead_code)]
impl ResultRow {
    /// Igaz, ha ez egy csoport-fej (nem levél).
    pub fn is_group_header(&self) -> bool {
        self.group_label.is_some()
    }
}

#[allow(dead_code)]
#[derive(Clone)]
pub enum UiEvent {
    /// Új log sor.
    Log { text: String, tag: LogTag },
    /// Progress bar + állapotsor frissítése (fájlszám alapú).
    Progress {
        current: usize,
        total: usize,
        phase: String,
    },
    /// Bájt-alapú részletes progress (hashelés / másolás), sebességgel és ETA-val.
    ProgressBytes {
        bytes_done: u64,
        bytes_total: u64,
        phase: String,
        file: Option<String>,
        speed_bps: u64,
        eta_secs: Option<f64>,
    },
    /// Eredményfa elem hozzáadása.
    AddResult(ResultRow),
    /// Minden eddigi eredmény törlése (új futás kezdetén).
    ClearResults,
    /// Minden log törlése.
    ClearLog,
    /// Progress bar 100%-ra állítása.
    ProgressDone,
    /// Állapotsor szövege.
    Status(String),
    /// Run gomb engedélyezése, Stop gomb tiltása.
    RunFinished,
    /// "Kész" üzenetablak.
    DoneInfo(String),
    /// Hibaüzenetablak (például forrás/cél ellenőrzés).
    ErrorBox(String),
}
