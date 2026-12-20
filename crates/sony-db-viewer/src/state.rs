use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use rune::Waker;
use rune_kit::shell::PaneState;
use sony_card::{HexSlice, SonyCard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    Overview,
    Gallery,
    Viewer,
    DbInp,
    DbPrv,
    DbInt,
    DbM4Root,
    DbAvchd,
    HexViewer,
}

impl NavSection {
    pub fn title(self) -> &'static str {
        match self {
            NavSection::Overview => "Card Overview",
            NavSection::Gallery => "Media Gallery",
            NavSection::Viewer => "Lightbox / Player",
            NavSection::DbInp => "AVIN0001.INP / .BNP",
            NavSection::DbPrv => "PRV00001.BIN",
            NavSection::DbInt => "AVIN0001.INT",
            NavSection::DbM4Root => "M4ROOT (XAVC S)",
            NavSection::DbAvchd => "AVCHD (BDMV)",
            NavSection::HexViewer => "Hex Inspector",
        }
    }
}

pub enum BgMessage {
    CardLoaded {
        path: PathBuf,
        result: Result<Box<SonyCard>, String>,
    },
    HexLoaded(Result<HexSlice, String>),
}

pub struct AppState {
    pub dark: bool,
    pub sidebar: PaneState,
    pub inspector: PaneState,
    pub nav: NavSection,
    pub card_path: Option<PathBuf>,
    pub card: Option<SonyCard>,
    pub loading_card: bool,
    pub error_banner: Option<String>,
    pub status_line: String,
    pub selected_asset_idx: Option<usize>,
    // Hex viewer state
    pub hex_file_path: Option<PathBuf>,
    pub hex_file_label: String,
    pub hex_offset: u64,
    pub hex_slice: Option<HexSlice>,
    pub hex_error: Option<String>,
    // Background channel
    pub waker: Option<Waker>,
    pub tx: Sender<BgMessage>,
    pub rx: Receiver<BgMessage>,
}

impl AppState {
    pub fn new(initial_path: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut s = Self {
            dark: true,
            sidebar: PaneState::new(236.0).range(180.0, 340.0),
            inspector: PaneState::new(300.0).range(240.0, 440.0).collapsed(),
            nav: NavSection::Overview,
            card_path: initial_path.clone(),
            card: None,
            loading_card: false,
            error_banner: None,
            status_line: "Ready — open a Sony camera memory card folder".into(),
            selected_asset_idx: None,
            hex_file_path: None,
            hex_file_label: String::new(),
            hex_offset: 0,
            hex_slice: None,
            hex_error: None,
            waker: None,
            tx,
            rx,
        };
        if let Some(p) = initial_path
            && p.exists()
        {
            s.load_card_sync_or_async(p, false);
        }
        s
    }

    /// Loads a Sony card either synchronously (for headless snapshots/tests) or on a worker thread.
    pub fn load_card_sync_or_async(&mut self, path: PathBuf, async_mode: bool) {
        self.card_path = Some(path.clone());
        self.error_banner = None;
        self.selected_asset_idx = None;
        self.hex_slice = None;
        self.hex_error = None;
        self.hex_offset = 0;

        if !async_mode {
            match SonyCard::open(&path) {
                Ok(card) => self.apply_loaded_card(path, card),
                Err(e) => {
                    self.loading_card = false;
                    self.error_banner = Some(format!("Failed to open {}: {e}", path.display()));
                    self.status_line = "Open failed".into();
                }
            }
            return;
        }

        self.loading_card = true;
        self.status_line = format!("Scanning {}…", path.display());
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = SonyCard::open(&path)
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx.send(BgMessage::CardLoaded { path, result });
            if let Some(w) = waker {
                w();
            }
        });
    }

    fn apply_loaded_card(&mut self, path: PathBuf, card: SonyCard) {
        self.loading_card = false;
        self.status_line = format!(
            "Loaded {} — {} assets ({} stills, {} video), {} files",
            path.display(),
            card.integrity.total_assets,
            card.integrity.still_count,
            card.integrity.video_count,
            card.files.len()
        );
        if !card.assets.is_empty() {
            self.selected_asset_idx = Some(0);
        }
        if let Some(first_file) = card
            .files
            .iter()
            .find(|f| f.relative_path.to_ascii_uppercase().ends_with("AVIN0001.INP"))
            .or_else(|| card.files.first())
        {
            let p = first_file.full_path.clone();
            let lbl = first_file.relative_path.clone();
            self.hex_file_path = Some(p.clone());
            self.hex_file_label = lbl.clone();
            self.hex_offset = 0;
            self.hex_slice = SonyCard::read_hex_slice(&p, &lbl, 0, 512).ok();
        }
        self.card = Some(card);
    }

    pub fn open_hex_file(&mut self, path: PathBuf, label: String, offset: u64) {
        self.hex_file_path = Some(path.clone());
        self.hex_file_label = label.clone();
        self.hex_offset = offset;
        self.nav = NavSection::HexViewer;
        match SonyCard::read_hex_slice(&path, &label, offset, 512) {
            Ok(slice) => {
                self.hex_slice = Some(slice);
                self.hex_error = None;
            }
            Err(e) => {
                self.hex_slice = None;
                self.hex_error = Some(e.to_string());
            }
        }
    }

    pub fn step_hex_offset(&mut self, delta: i64) {
        let Some(path) = self.hex_file_path.clone() else {
            return;
        };
        let label = self.hex_file_label.clone();
        let max_off = self
            .hex_slice
            .as_ref()
            .map(|s| s.total_size.saturating_sub(16))
            .unwrap_or(0);
        let next = if delta < 0 {
            self.hex_offset.saturating_sub(delta.unsigned_abs())
        } else {
            self.hex_offset.saturating_add(delta as u64).min(max_off)
        };
        self.open_hex_file(path, label, next);
    }

    pub fn drain_bg(&mut self) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.rx.try_recv() {
            changed = true;
            match msg {
                BgMessage::CardLoaded { path, result } => match result {
                    Ok(card) => self.apply_loaded_card(path, *card),
                    Err(e) => {
                        self.loading_card = false;
                        self.error_banner = Some(format!("Failed to open {}: {e}", path.display()));
                        self.status_line = "Open failed".into();
                    }
                },
                BgMessage::HexLoaded(res) => match res {
                    Ok(slice) => {
                        self.hex_slice = Some(slice);
                        self.hex_error = None;
                    }
                    Err(e) => {
                        self.hex_error = Some(e);
                    }
                },
            }
        }
        changed
    }

    pub fn default_card_path() -> Option<PathBuf> {
        let d = Path::new(r"D:\");
        if d.join("AVF_INFO").exists() || d.join("DCIM").exists() {
            Some(d.to_path_buf())
        } else {
            None
        }
    }
}
