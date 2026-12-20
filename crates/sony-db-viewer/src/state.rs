use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use rune::{Pixels, TextEdit, Waker};
use rune_kit::shell::PaneState;
use sony_card::arw::{ArwMetadata, RgbHistogram, decode_jpeg_rgba};
use sony_card::{HexSlice, MediaAsset, MediaKind, SonyCard};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFilter {
    All,
    Stills,
    Video,
    HasFaces,
    DeletedJpg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    DisplayIndex,
    Timestamp,
    Filename,
    SizeDesc,
    IsoDesc,
}

impl SortOrder {
    pub fn label(self) -> &'static str {
        match self {
            SortOrder::DisplayIndex => "DB Order",
            SortOrder::Timestamp => "Date",
            SortOrder::Filename => "Name",
            SortOrder::SizeDesc => "Size",
            SortOrder::IsoDesc => "ISO",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SortOrder::DisplayIndex => SortOrder::Timestamp,
            SortOrder::Timestamp => SortOrder::Filename,
            SortOrder::Filename => SortOrder::SizeDesc,
            SortOrder::SizeDesc => SortOrder::IsoDesc,
            SortOrder::IsoDesc => SortOrder::DisplayIndex,
        }
    }
}

pub enum BgMessage {
    CardLoaded {
        path: PathBuf,
        result: Result<Box<SonyCard>, String>,
    },
    ThumbLoaded {
        asset_id: String,
        pixels: Option<(u32, u32, Vec<u8>)>,
        arw_meta: Option<Box<ArwMetadata>>,
        histogram: Option<Box<RgbHistogram>>,
    },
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
    // Gallery filters
    pub media_filter: MediaFilter,
    pub lens_filter: Option<String>,
    pub search: TextEdit,
    pub sort_order: SortOrder,
    // Caches populated asynchronously off the UI thread
    pub thumbs: HashMap<String, Pixels>,
    pub arw_metas: HashMap<String, ArwMetadata>,
    pub histograms: HashMap<String, RgbHistogram>,
    pub pending_thumbs: HashSet<String>,
    pub failed_thumbs: HashSet<String>,
    // DB cross-jump target
    pub selected_inp_id: Option<u32>,
    pub selected_prv_idx: Option<usize>,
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
            sidebar: PaneState::new(226.0).range(180.0, 320.0),
            inspector: PaneState::new(300.0).range(250.0, 440.0),
            nav: NavSection::Overview,
            card_path: initial_path.clone(),
            card: None,
            loading_card: false,
            error_banner: None,
            status_line: "Ready — open a Sony camera memory card folder".into(),
            selected_asset_idx: None,
            media_filter: MediaFilter::All,
            lens_filter: None,
            search: TextEdit::new(""),
            sort_order: SortOrder::DisplayIndex,
            thumbs: HashMap::new(),
            arw_metas: HashMap::new(),
            histograms: HashMap::new(),
            pending_thumbs: HashSet::new(),
            failed_thumbs: HashSet::new(),
            selected_inp_id: None,
            selected_prv_idx: None,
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

    pub fn load_card_sync_or_async(&mut self, path: PathBuf, async_mode: bool) {
        self.card_path = Some(path.clone());
        self.error_banner = None;
        self.selected_asset_idx = None;
        self.thumbs.clear();
        self.arw_metas.clear();
        self.histograms.clear();
        self.pending_thumbs.clear();
        self.failed_thumbs.clear();
        self.lens_filter = None;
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
            self.nav = NavSection::Gallery;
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

    pub fn filtered_asset_indices(&self) -> Vec<usize> {
        let Some(card) = &self.card else {
            return Vec::new();
        };
        let query = self.search.text.trim().to_ascii_lowercase();
        let mut out: Vec<usize> = card
            .assets
            .iter()
            .enumerate()
            .filter(|(_, a)| match self.media_filter {
                MediaFilter::All => true,
                MediaFilter::Stills => !matches!(a.kind, MediaKind::VideoMp4 | MediaKind::VideoMts),
                MediaFilter::Video => matches!(a.kind, MediaKind::VideoMp4 | MediaKind::VideoMts),
                MediaFilter::HasFaces => a.has_faces(),
                MediaFilter::DeletedJpg => a.has_deleted_jpg(),
            })
            .filter(|(_, a)| {
                if let Some(lens) = &self.lens_filter {
                    self.arw_metas
                        .get(&a.id)
                        .is_some_and(|m| &m.lens_model == lens)
                } else {
                    true
                }
            })
            .filter(|(_, a)| {
                if query.is_empty() {
                    return true;
                }
                if a.stem.to_ascii_lowercase().contains(&query) {
                    return true;
                }
                if let Some(m) = self.arw_metas.get(&a.id)
                    && (m.lens_model.to_ascii_lowercase().contains(&query)
                        || m.model.to_ascii_lowercase().contains(&query))
                {
                    return true;
                }
                false
            })
            .map(|(i, _)| i)
            .collect();

        out.sort_by(|&ia, &ib| {
            let a = &card.assets[ia];
            let b = &card.assets[ib];
            match self.sort_order {
                SortOrder::DisplayIndex => a
                    .display_index
                    .unwrap_or(u32::MAX)
                    .cmp(&b.display_index.unwrap_or(u32::MAX))
                    .then_with(|| a.stem.cmp(&b.stem)),
                SortOrder::Timestamp => a.timestamp.cmp(&b.timestamp).then_with(|| a.stem.cmp(&b.stem)),
                SortOrder::Filename => a.stem.cmp(&b.stem),
                SortOrder::SizeDesc => b.display_size().cmp(&a.display_size()),
                SortOrder::IsoDesc => {
                    let iso_a = self.arw_metas.get(&a.id).and_then(|m| m.iso).unwrap_or(0);
                    let iso_b = self.arw_metas.get(&b.id).and_then(|m| m.iso).unwrap_or(0);
                    iso_b.cmp(&iso_a).then_with(|| a.stem.cmp(&b.stem))
                }
            }
        });
        out
    }

    pub fn known_lenses(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for m in self.arw_metas.values() {
            if !m.lens_model.is_empty() {
                set.insert(m.lens_model.clone());
            }
        }
        set.into_iter().collect()
    }

    pub fn selected_asset(&self) -> Option<&MediaAsset> {
        let card = self.card.as_ref()?;
        self.selected_asset_idx.and_then(|i| card.assets.get(i))
    }

    pub fn select_by_stem(&mut self, stem: &str) -> bool {
        let Some(card) = &self.card else {
            return false;
        };
        if let Some(idx) = card
            .assets
            .iter()
            .position(|a| a.stem.eq_ignore_ascii_case(stem))
        {
            self.selected_asset_idx = Some(idx);
            true
        } else {
            false
        }
    }

    pub fn preload_thumbs_sync(&mut self, limit: usize) {
        let Some(card) = &self.card else {
            return;
        };
        let mut jobs = Vec::new();
        for a in card.assets.iter().take(limit) {
            if self.thumbs.contains_key(&a.id) {
                continue;
            }
            jobs.push((
                a.id.clone(),
                a.raw_path.clone(),
                a.video_thumb_path.clone(),
            ));
        }
        for (id, raw_p, vid_t) in jobs {
            let (px, meta, hist) = load_asset_thumb_and_meta(raw_p.as_deref(), vid_t.as_deref());
            if let Some((w, h, rgba)) = px {
                self.thumbs.insert(id.clone(), Pixels::from_rgba(w, h, rgba));
            }
            if let Some(m) = meta {
                self.arw_metas.insert(id.clone(), m);
            }
            if let Some(h) = hist {
                self.histograms.insert(id, h);
            }
        }
    }

    pub fn request_missing_thumbs(&mut self) {
        if self.pending_thumbs.len() >= 6 {
            return;
        }
        let Some(card) = &self.card else {
            return;
        };
        let mut to_load = Vec::new();
        if let Some(idx) = self.selected_asset_idx
            && let Some(a) = card.assets.get(idx)
            && !self.thumbs.contains_key(&a.id)
            && !self.pending_thumbs.contains(&a.id)
            && !self.failed_thumbs.contains(&a.id)
        {
            to_load.push((a.id.clone(), a.raw_path.clone(), a.video_thumb_path.clone()));
        }
        for a in card.assets.iter() {
            if to_load.len() + self.pending_thumbs.len() >= 8 {
                break;
            }
            if !self.thumbs.contains_key(&a.id)
                && !self.pending_thumbs.contains(&a.id)
                && !self.failed_thumbs.contains(&a.id)
                && !to_load.iter().any(|(id, _, _)| id == &a.id)
            {
                to_load.push((a.id.clone(), a.raw_path.clone(), a.video_thumb_path.clone()));
            }
        }
        for (id, raw_p, vid_t) in to_load {
            self.pending_thumbs.insert(id.clone());
            let tx = self.tx.clone();
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let (px, meta, hist) = load_asset_thumb_and_meta(raw_p.as_deref(), vid_t.as_deref());
                let _ = tx.send(BgMessage::ThumbLoaded {
                    asset_id: id,
                    pixels: px,
                    arw_meta: meta.map(Box::new),
                    histogram: hist.map(Box::new),
                });
                if let Some(w) = waker {
                    w();
                }
            });
        }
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

    pub fn jump_to_inp_record(&mut self, id: u32) {
        self.selected_inp_id = Some(id);
        self.nav = NavSection::DbInp;
    }

    pub fn jump_to_prv_entry(&mut self, idx: usize) {
        self.selected_prv_idx = Some(idx);
        self.nav = NavSection::DbPrv;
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
                BgMessage::ThumbLoaded {
                    asset_id,
                    pixels,
                    arw_meta,
                    histogram,
                } => {
                    self.pending_thumbs.remove(&asset_id);
                    if let Some((w, h, rgba)) = pixels {
                        self.thumbs
                            .insert(asset_id.clone(), Pixels::from_rgba(w, h, rgba));
                    } else {
                        self.failed_thumbs.insert(asset_id.clone());
                    }
                    if let Some(m) = arw_meta {
                        self.arw_metas.insert(asset_id.clone(), *m);
                    }
                    if let Some(h) = histogram {
                        self.histograms.insert(asset_id, *h);
                    }
                }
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

fn load_asset_thumb_and_meta(
    raw_path: Option<&Path>,
    video_thumb_path: Option<&Path>,
) -> (
    Option<(u32, u32, Vec<u8>)>,
    Option<ArwMetadata>,
    Option<RgbHistogram>,
) {
    if let Some(p) = raw_path {
        let Ok(meta) = ArwMetadata::open(p) else {
            return (None, None, None);
        };
        let decoded = meta.decode_thumb_rgba(p).ok();
        let hist = decoded.as_ref().map(|d| RgbHistogram::from_rgba(&d.pixels));
        let px = decoded.map(|d| (d.width, d.height, d.pixels));
        return (px, Some(meta), hist);
    }
    if let Some(tp) = video_thumb_path
        && let Ok(bytes) = std::fs::read(tp)
        && let Ok(decoded) = decode_jpeg_rgba(&bytes)
    {
        let hist = RgbHistogram::from_rgba(&decoded.pixels);
        return (
            Some((decoded.width, decoded.height, decoded.pixels)),
            None,
            Some(hist),
        );
    }
    (None, None, None)
}
