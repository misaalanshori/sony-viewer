use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use rune::{MediaSource, Pixels, Player, PlayerState, TextEdit, ThumbnailPrecision, Thumbnails, Waker};
use rune_kit::shell::PaneState;
use sony_card::arw::{ArwMetadata, RgbHistogram, decode_jpeg_rgba};
use sony_card::arw2_raw::{RawDevelopOptions, decode_arw2_with_options};
use sony_card::mp4_meta::{Mp4Metadata, RtmdSample};
use sony_card::{HexSlice, MediaAsset, MediaKind, SonyCard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    Home,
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
            NavSection::Home => "Main Menu",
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

pub struct CachedPreview {
    pub pixels: Pixels,
    pub width: u32,
    pub height: u32,
    pub histogram: RgbHistogram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeMode {
    EmbeddedPreview,
    Arw2Raw14Bit,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VideoRemuxState {
    #[default]
    Idle,
    Remuxing { req_id: u64 },
    Remuxed { note: String },
    Failed { error: String },
}

pub fn remux_temp_path(src_path: &Path, stem: &str) -> PathBuf {
    let canonical = std::fs::canonicalize(src_path).unwrap_or_else(|_| src_path.to_path_buf());
    let meta = std::fs::metadata(src_path).ok();
    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime_nanos = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in canonical.to_string_lossy().as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for b in len.to_le_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for b in mtime_nanos.to_le_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let safe_stem: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    std::env::temp_dir().join(format!("sony_db_viewer_preview_{safe_stem}_{hash:016x}.mp4"))
}

#[derive(Debug, Clone)]
pub struct NormalizedFaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub label: String,
}

/// Transforms a Sony `0x0032` face detection box from native sensor coords `(x, y, w, h)`
/// inside `(src_w, src_h)` into normalized `[0..1]` display coords after EXIF orientation.
#[allow(clippy::too_many_arguments)]
pub fn transform_face_box(
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    src_w: f32,
    src_h: f32,
    orientation: u16,
    label: String,
) -> NormalizedFaceBox {
    let sw = src_w.max(1.0);
    let sh = src_h.max(1.0);
    let (fx, fy, fw, fh) = (x as f32, y as f32, w as f32, h as f32);
    let (nx, ny, nw, nh) = match orientation {
        8 => (fy / sh, (sw - fx - fw) / sw, fh / sh, fw / sw),
        6 => ((sh - fy - fh) / sh, fx / sw, fh / sh, fw / sw),
        3 => ((sw - fx - fw) / sw, (sh - fy - fh) / sh, fw / sw, fh / sh),
        _ => (fx / sw, fy / sh, fw / sw, fh / sh),
    };
    NormalizedFaceBox {
        x: nx.clamp(0.0, 1.0),
        y: ny.clamp(0.0, 1.0),
        w: nw.clamp(0.0, 1.0 - nx.clamp(0.0, 1.0)),
        h: nh.clamp(0.0, 1.0 - ny.clamp(0.0, 1.0)),
        label,
    }
}

pub enum BgMessage {
    CardLoaded {
        card_gen: u64,
        path: PathBuf,
        result: Result<Box<SonyCard>, String>,
    },
    ThumbLoaded {
        card_gen: u64,
        asset_id: String,
        pixels: Option<(u32, u32, Vec<u8>)>,
        arw_meta: Option<Box<ArwMetadata>>,
        histogram: Option<Box<RgbHistogram>>,
    },
    PreviewLoaded {
        card_gen: u64,
        key: String,
        result: Result<(u32, u32, Vec<u8>, Box<RgbHistogram>), String>,
    },
    VideoRemuxed {
        card_gen: u64,
        req_id: u64,
        asset_id: String,
        result: Result<PathBuf, String>,
    },
    DrivesScanned {
        scan_gen: u64,
        cards: Vec<sony_card::DetectedCard>,
    },
}

pub const MAX_RECENT_CARDS: usize = 8;

pub fn default_recent_cards_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("sony-db-viewer").join("recent_cards.txt"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))
            .map(|d| d.join("sony-db-viewer").join("recent_cards.txt"))
    }
}

pub fn load_recent_cards_from(path: &Path) -> Vec<PathBuf> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .take(MAX_RECENT_CARDS)
        .collect()
}

pub fn save_recent_cards_to(path: &Path, items: &[PathBuf]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let body: String = items
        .iter()
        .take(MAX_RECENT_CARDS)
        .map(|p| format!("{}\n", p.to_string_lossy()))
        .collect();
    let _ = std::fs::write(path, body);
}

fn path_eq_key(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        s.trim_end_matches('\\').to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        s.trim_end_matches('/').to_string()
    }
}

pub fn record_recent_card_to(path: Option<&Path>, items: &mut Vec<PathBuf>, card_root: PathBuf) {
    let key = path_eq_key(&card_root);
    items.retain(|existing| path_eq_key(existing) != key);
    items.insert(0, card_root);
    items.truncate(MAX_RECENT_CARDS);
    if let Some(p) = path {
        save_recent_cards_to(p, items);
    }
}

pub struct AppState {
    pub dark: bool,
    pub sidebar: PaneState,
    pub inspector: PaneState,
    pub nav: NavSection,
    pub card_gen: u64,
    pub card_path: Option<PathBuf>,
    pub card: Option<SonyCard>,
    pub loading_card: bool,
    pub detected_cards: Vec<sony_card::DetectedCard>,
    pub scanning_drives: bool,
    pub drive_scan_gen: u64,
    pub recent_cards: Vec<PathBuf>,
    pub error_banner: Option<String>,
    pub status_line: String,
    pub selected_asset_idx: Option<usize>,
    // Gallery filters
    pub media_filter: MediaFilter,
    pub lens_filter: Option<String>,
    pub search: TextEdit,
    pub sort_order: SortOrder,
    pub gallery_cols: usize,
    pub gallery_pinch_accum: f32,
    // Caches populated asynchronously off the UI thread
    pub thumbs: HashMap<String, Pixels>,
    pub arw_metas: HashMap<String, ArwMetadata>,
    pub histograms: HashMap<String, RgbHistogram>,
    pub pending_thumbs: HashSet<String>,
    pub failed_thumbs: HashSet<String>,
    // Lightbox state
    pub decode_mode: DecodeMode,
    pub raw_opts: RawDevelopOptions,
    pub show_faces: bool,
    pub zoom: f32,
    pub pan: (f32, f32),
    pub lightbox_stage_size: (f32, f32),
    pub lightbox_swipe_accum: f32,
    pub lightbox_swipe_triggered: bool,
    pub lightbox_dragging_pan: bool,
    pub previews: HashMap<String, CachedPreview>,
    pub pending_previews: HashSet<String>,
    pub preview_errors: HashMap<String, String>,
    // Video player state
    pub video_asset_id: Option<String>,
    pub video_player: Option<Player>,
    pub video_filmstrip: Option<Thumbnails>,
    pub video_remux_state: VideoRemuxState,
    pub video_remux_seq: u64,
    pub video_last_time: f64,
    pub video_rtmd_sample: Option<RtmdSample>,
    pub video_rtmd_frame: Option<usize>,
    // DB cross-jump target
    pub inp_type_filter: Option<u16>,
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
            nav: NavSection::Home,
            card_gen: 0,
            card_path: None,
            card: None,
            loading_card: false,
            detected_cards: Vec::new(),
            scanning_drives: false,
            drive_scan_gen: 0,
            recent_cards: default_recent_cards_path()
                .as_deref()
                .map(load_recent_cards_from)
                .unwrap_or_default(),
            error_banner: None,
            status_line: "Ready — open a Sony camera memory card folder".into(),
            selected_asset_idx: None,
            media_filter: MediaFilter::All,
            lens_filter: None,
            search: TextEdit::new(""),
            sort_order: SortOrder::DisplayIndex,
            gallery_cols: 4,
            gallery_pinch_accum: 0.0,
            thumbs: HashMap::new(),
            arw_metas: HashMap::new(),
            histograms: HashMap::new(),
            pending_thumbs: HashSet::new(),
            failed_thumbs: HashSet::new(),
            decode_mode: DecodeMode::EmbeddedPreview,
            raw_opts: RawDevelopOptions::default(),
            show_faces: true,
            zoom: 1.0,
            pan: (0.0, 0.0),
            lightbox_stage_size: (820.0, 620.0),
            lightbox_swipe_accum: 0.0,
            lightbox_swipe_triggered: false,
            lightbox_dragging_pan: false,
            previews: HashMap::new(),
            pending_previews: HashSet::new(),
            preview_errors: HashMap::new(),
            video_asset_id: None,
            video_player: None,
            video_filmstrip: None,
            video_remux_state: VideoRemuxState::Idle,
            video_remux_seq: 0,
            video_last_time: 0.0,
            video_rtmd_sample: None,
            video_rtmd_frame: None,
            inp_type_filter: None,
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
        if let Some(p) = initial_path {
            s.load_card_sync_or_async(p, false);
        }
        s
    }

    pub fn set_nav(&mut self, target: NavSection) {
        if self.nav == NavSection::Viewer && target != NavSection::Viewer {
            self.stop_video_player();
        }
        self.nav = target;
    }

    pub fn stop_video_player(&mut self) {
        if let Some(p) = &self.video_player {
            p.pause();
        }
        self.video_asset_id = None;
        self.video_player = None;
        self.video_filmstrip = None;
        self.video_remux_state = VideoRemuxState::Idle;
        self.video_last_time = 0.0;
        self.video_rtmd_sample = None;
        self.video_rtmd_frame = None;
    }

    fn clear_card_session_state(&mut self) {
        self.stop_video_player();
        self.card = None;
        self.card_path = None;
        self.loading_card = false;
        self.error_banner = None;
        self.selected_asset_idx = None;
        self.media_filter = MediaFilter::All;
        self.lens_filter = None;
        self.search = TextEdit::new("");
        self.gallery_pinch_accum = 0.0;
        self.thumbs.clear();
        self.arw_metas.clear();
        self.histograms.clear();
        self.pending_thumbs.clear();
        self.failed_thumbs.clear();
        self.previews.clear();
        self.pending_previews.clear();
        self.preview_errors.clear();
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.lightbox_swipe_accum = 0.0;
        self.lightbox_swipe_triggered = false;
        self.lightbox_dragging_pan = false;
        self.inp_type_filter = None;
        self.selected_inp_id = None;
        self.selected_prv_idx = None;
        self.hex_file_path = None;
        self.hex_file_label.clear();
        self.hex_offset = 0;
        self.hex_slice = None;
        self.hex_error = None;
    }

    pub fn load_card_sync_or_async(&mut self, path: PathBuf, async_mode: bool) {
        self.card_gen = self.card_gen.wrapping_add(1);
        let card_gen = self.card_gen;
        self.clear_card_session_state();
        self.card_path = Some(path.clone());

        if !async_mode {
            match SonyCard::open(&path) {
                Ok(card) => self.apply_loaded_card(path, card),
                Err(e) => {
                    self.loading_card = false;
                    self.card_path = None;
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
            let _ = tx.send(BgMessage::CardLoaded {
                card_gen,
                path,
                result,
            });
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
            self.set_nav(NavSection::Gallery);
        } else if matches!(self.nav, NavSection::Home | NavSection::Viewer) {
            self.set_nav(NavSection::Overview);
        }
        let rec_path = default_recent_cards_path();
        record_recent_card_to(rec_path.as_deref(), &mut self.recent_cards, path);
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

    pub fn select_asset_idx(&mut self, idx: usize) -> bool {
        let in_bounds = self.card.as_ref().is_some_and(|c| idx < c.assets.len());
        if !in_bounds {
            return false;
        }
        if self.selected_asset_idx != Some(idx) {
            self.selected_asset_idx = Some(idx);
            self.lightbox_reset_view();
            self.stop_video_player();
        }
        true
    }

    pub fn select_by_stem(&mut self, stem: &str) -> bool {
        let Some(idx) = self
            .card
            .as_ref()
            .and_then(|c| c.assets.iter().position(|a| a.stem.eq_ignore_ascii_case(stem)))
        else {
            return false;
        };
        self.select_asset_idx(idx)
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
        let card_gen = self.card_gen;
        for (id, raw_p, vid_t) in to_load {
            self.pending_thumbs.insert(id.clone());
            let tx = self.tx.clone();
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let (px, meta, hist) = load_asset_thumb_and_meta(raw_p.as_deref(), vid_t.as_deref());
                let _ = tx.send(BgMessage::ThumbLoaded {
                    card_gen,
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
        self.set_nav(NavSection::HexViewer);
        match SonyCard::read_hex_slice(&path, &label, offset, 512) {
            Ok(slice) => {
                if slice.total_size > 0 && offset >= slice.total_size {
                    let clamped = slice.total_size.saturating_sub(16) & !15;
                    self.hex_offset = clamped;
                    match SonyCard::read_hex_slice(&path, &label, clamped, 512) {
                        Ok(clamped_slice) => {
                            self.hex_slice = Some(clamped_slice);
                            self.hex_error = None;
                        }
                        Err(e) => {
                            self.hex_slice = None;
                            self.hex_error = Some(e.to_string());
                        }
                    }
                } else {
                    self.hex_slice = Some(slice);
                    self.hex_error = None;
                }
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

    pub fn lightbox_reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.lightbox_swipe_accum = 0.0;
        self.lightbox_swipe_triggered = false;
        self.lightbox_dragging_pan = false;
    }

    pub fn lightbox_zoom_by(&mut self, factor: f32, anchor: Option<(f32, f32)>) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let old_zoom = self.zoom.max(1.0);
        let new_zoom = (old_zoom * factor).clamp(1.0, 6.0);
        if new_zoom <= 1.001 {
            self.zoom = 1.0;
            self.pan = (0.0, 0.0);
            return;
        }
        if let Some((ax, ay)) = anchor
            && ax.is_finite()
            && ay.is_finite()
        {
            let (sw, sh) = self.lightbox_stage_size;
            let ox = ax - sw * 0.5;
            let oy = ay - sh * 0.5;
            let ratio = new_zoom / old_zoom;
            self.pan.0 = self.pan.0 * ratio + ox * (1.0 - ratio);
            self.pan.1 = self.pan.1 * ratio + oy * (1.0 - ratio);
        }
        self.zoom = new_zoom;
        self.clamp_lightbox_pan();
    }

    pub fn lightbox_pan_by(&mut self, dx: f32, dy: f32) {
        if self.zoom <= 1.0 || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        self.pan.0 += dx;
        self.pan.1 += dy;
        self.clamp_lightbox_pan();
    }

    pub fn lightbox_set_pan(&mut self, x: f32, y: f32) {
        if self.zoom <= 1.0 || !x.is_finite() || !y.is_finite() {
            return;
        }
        self.pan = (x, y);
        self.clamp_lightbox_pan();
    }

    fn clamp_lightbox_pan(&mut self) {
        let (sw, sh) = self.lightbox_stage_size;
        let max_x = ((sw * (self.zoom - 1.0) * 0.6).max(300.0 * (self.zoom - 1.0))).max(0.0);
        let max_y = ((sh * (self.zoom - 1.0) * 0.6).max(240.0 * (self.zoom - 1.0))).max(0.0);
        self.pan.0 = self.pan.0.clamp(-max_x, max_x);
        self.pan.1 = self.pan.1.clamp(-max_y, max_y);
    }

    pub fn lightbox_toggle_double_tap_zoom(&mut self, anchor: Option<(f32, f32)>) {
        if self.zoom > 1.05 {
            self.lightbox_reset_view();
        } else {
            self.lightbox_zoom_by(2.5 / self.zoom.max(1.0), anchor);
        }
    }

    pub fn adjust_gallery_cols(&mut self, delta: isize) {
        self.gallery_cols = (self.gallery_cols as isize + delta).clamp(2, 6) as usize;
    }

    pub fn apply_gallery_pinch(&mut self, delta: f32) {
        if !delta.is_finite() {
            return;
        }
        self.gallery_pinch_accum += delta;
        while self.gallery_pinch_accum >= 0.22 {
            self.adjust_gallery_cols(-1);
            self.gallery_pinch_accum -= 0.22;
        }
        while self.gallery_pinch_accum <= -0.22 {
            self.adjust_gallery_cols(1);
            self.gallery_pinch_accum += 0.22;
        }
    }

    pub fn step_selected_asset(&mut self, delta: isize) {
        let len = match &self.card {
            Some(c) if !c.assets.is_empty() => c.assets.len() as isize,
            _ => return,
        };
        let cur = self.selected_asset_idx.unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(len) as usize;
        if !self.select_asset_idx(next) || self.selected_asset_idx == Some(next) {
            self.lightbox_reset_view();
        }
    }

    pub fn preview_cache_key(&self, asset_id: &str) -> String {
        match self.decode_mode {
            DecodeMode::EmbeddedPreview => format!("{asset_id}:preview"),
            DecodeMode::Arw2Raw14Bit => format!(
                "{asset_id}:raw:c{}:l{}:wb{:?}",
                u8::from(self.raw_opts.apply_sony_color_profile),
                u8::from(self.raw_opts.apply_lens_profile),
                self.raw_opts.wb_preset
            ),
        }
    }

    pub fn active_histogram(&self, asset_id: &str) -> Option<&RgbHistogram> {
        let key = self.preview_cache_key(asset_id);
        self.previews
            .get(&key)
            .map(|p| &p.histogram)
            .or_else(|| self.histograms.get(asset_id))
    }

    pub fn retry_failed_thumbs(&mut self) {
        self.failed_thumbs.clear();
        self.request_missing_thumbs();
    }

    pub fn retry_selected_preview(&mut self) {
        let Some(asset) = self.selected_asset() else {
            return;
        };
        let key = self.preview_cache_key(&asset.id);
        self.preview_errors.remove(&key);
        self.ensure_selected_preview();
    }

    pub fn preload_selected_preview_sync(&mut self) {
        let Some(asset) = self.selected_asset().cloned() else {
            return;
        };
        let key = self.preview_cache_key(&asset.id);
        if self.previews.contains_key(&key) {
            return;
        }
        let Some(p) = asset.raw_path.as_deref() else {
            return;
        };
        let meta = self
            .arw_metas
            .get(&asset.id)
            .cloned()
            .or_else(|| ArwMetadata::open(p).ok());
        if let Some(m) = meta {
            let res = match self.decode_mode {
                DecodeMode::EmbeddedPreview => m.decode_preview_rgba(p),
                DecodeMode::Arw2Raw14Bit => decode_arw2_with_options(p, &m, 2, self.raw_opts),
            };
            if let Ok(img) = res {
                let hist = RgbHistogram::from_rgba(&img.pixels);
                let (w, h) = (img.width, img.height);
                self.previews.insert(
                    key,
                    CachedPreview {
                        pixels: Pixels::from_rgba(w, h, img.pixels),
                        width: w,
                        height: h,
                        histogram: hist,
                    },
                );
            }
            self.arw_metas.entry(asset.id).or_insert(m);
        }
    }

    pub fn ensure_selected_preview(&mut self) {
        let Some(asset) = self.selected_asset().cloned() else {
            return;
        };
        if matches!(asset.kind, MediaKind::VideoMp4 | MediaKind::VideoMts) {
            self.ensure_video_player(&asset);
            return;
        }
        if self.video_player.is_some() || self.video_asset_id.is_some() {
            self.stop_video_player();
        }
        let key = self.preview_cache_key(&asset.id);
        if self.previews.contains_key(&key)
            || self.pending_previews.contains(&key)
            || self.preview_errors.contains_key(&key)
        {
            return;
        }
        let Some(raw_path) = asset.raw_path.clone() else {
            return;
        };
        let mode = self.decode_mode;
        let raw_opts = self.raw_opts;
        let cached_meta = self.arw_metas.get(&asset.id).cloned();
        self.pending_previews.insert(key.clone());
        let card_gen = self.card_gen;
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let meta = match cached_meta {
                    Some(m) => m,
                    None => ArwMetadata::open(&raw_path).map_err(|e| e.to_string())?,
                };
                let img = match mode {
                    DecodeMode::EmbeddedPreview => {
                        meta.decode_preview_rgba(&raw_path).map_err(|e| e.to_string())?
                    }
                    DecodeMode::Arw2Raw14Bit => {
                        decode_arw2_with_options(&raw_path, &meta, 2, raw_opts)
                            .map_err(|e| e.to_string())?
                    }
                };
                let hist = RgbHistogram::from_rgba(&img.pixels);
                Ok((img.width, img.height, img.pixels, Box::new(hist)))
            })();
            let _ = tx.send(BgMessage::PreviewLoaded {
                card_gen,
                key,
                result,
            });
            if let Some(w) = waker {
                w();
            }
        });
    }

    pub fn retry_video_remux(&mut self) {
        if !matches!(self.video_remux_state, VideoRemuxState::Failed { .. }) {
            return;
        }
        let Some(asset) = self.selected_asset().cloned() else {
            return;
        };
        if !matches!(asset.kind, MediaKind::VideoMp4 | MediaKind::VideoMts) {
            return;
        }
        if let Some(vp) = asset.video_path.clone() {
            self.start_video_remux(asset.id, vp, asset.stem);
        }
    }

    pub fn ensure_video_player(&mut self, asset: &MediaAsset) {
        let Some(path) = asset.video_path.as_ref() else {
            return;
        };
        if self.video_asset_id.as_deref() == Some(asset.id.as_str())
            && self.video_player.is_some()
        {
            // Check if Windows Media Foundation failed on XAVC S `twos` LPCM audio; if so, remux via ffmpeg!
            if let Some(p) = &self.video_player
                && matches!(p.state(), PlayerState::Failed(_))
                && self.video_remux_state == VideoRemuxState::Idle
            {
                self.start_video_remux(asset.id.clone(), path.clone(), asset.stem.clone());
            }
            return;
        }
        self.stop_video_player();
        let src = MediaSource::from(path.to_string_lossy().into_owned());
        let player = Player::new(src.clone());
        player.set_looping(true);
        player.set_muted(true);
        if let Some(w) = &self.waker {
            player.set_waker(w.clone());
        }
        player.play();

        self.video_asset_id = Some(asset.id.clone());
        self.video_player = Some(player);
        self.video_filmstrip = None;
        self.video_remux_state = VideoRemuxState::Idle;
        self.video_last_time = 0.0;
        self.video_rtmd_frame = Some(0);
        self.video_rtmd_sample = asset
            .mp4_meta
            .as_ref()
            .and_then(|m| m.rtmd_track.as_ref())
            .and_then(|rt| rt.sampled_frames.first().cloned());
    }

    fn start_video_remux(&mut self, asset_id: String, src_path: PathBuf, stem: String) {
        self.video_remux_seq = self.video_remux_seq.wrapping_add(1);
        let req_id = self.video_remux_seq;
        self.video_remux_state = VideoRemuxState::Remuxing { req_id };
        let card_gen = self.card_gen;
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let out_path = remux_temp_path(&src_path, &stem);
            let part_path = out_path.with_extension(format!("part.{}.{req_id}.mp4", std::process::id()));
            let res = if out_path.exists()
                && std::fs::metadata(&out_path)
                    .map(|m| m.len() > 1024)
                    .unwrap_or(false)
            {
                Ok(out_path)
            } else {
                std::process::Command::new("ffmpeg")
                    .args([
                        "-y",
                        "-i",
                        &src_path.to_string_lossy(),
                        "-c:v",
                        "copy",
                        "-c:a",
                        "aac",
                        "-b:a",
                        "192k",
                        &part_path.to_string_lossy(),
                    ])
                    .output()
                    .map_err(|e| format!("ffmpeg launch failed: {e}"))
                    .and_then(|o| {
                        if o.status.success() {
                            match std::fs::rename(&part_path, &out_path) {
                                Ok(()) => Ok(out_path),
                                Err(_) if out_path.exists() => {
                                    let _ = std::fs::remove_file(&part_path);
                                    Ok(out_path)
                                }
                                Err(e) => {
                                    let _ = std::fs::remove_file(&part_path);
                                    Err(format!("remux rename failed: {e}"))
                                }
                            }
                        } else {
                            let _ = std::fs::remove_file(&part_path);
                            Err(format!(
                                "ffmpeg exited {}: {}",
                                o.status,
                                String::from_utf8_lossy(&o.stderr)
                                    .lines()
                                    .last()
                                    .unwrap_or("")
                            ))
                        }
                    })
            };
            let _ = tx.send(BgMessage::VideoRemuxed {
                card_gen,
                req_id,
                asset_id,
                result: res,
            });
            if let Some(w) = waker {
                w();
            }
        });
    }

    pub fn poll_video_updates(&mut self) -> bool {
        let mut changed = false;
        let Some(asset) = self.selected_asset().cloned() else {
            return false;
        };
        if !matches!(asset.kind, MediaKind::VideoMp4 | MediaKind::VideoMts) {
            return false;
        }
        if let Some(p) = &self.video_player {
            let t = p.time();
            if (t - self.video_last_time).abs() > 0.02 {
                self.video_last_time = t;
                changed = true;
            }
            if self.video_filmstrip.is_none()
                && let Some(dur) = p.duration().filter(|d| *d > 0.0)
            {
                let times = (0..8).map(|i| (i as f64 + 0.5) * dur / 8.0);
                let mut req = Thumbnails::request(p.source().clone())
                    .times(times)
                    .max_size(160)
                    .precision(ThumbnailPrecision::NearestKeyframe);
                if let Some(w) = &self.waker {
                    req = req.waker(w.clone());
                }
                self.video_filmstrip = Some(req.start());
                changed = true;
            }
            if let Some(rtmd) = asset.mp4_meta.as_ref().and_then(|m| m.rtmd_track.as_ref())
                && let Some(vp) = asset.video_path.as_deref()
            {
                let fps = p
                    .frame_duration()
                    .filter(|d| *d > 0.0)
                    .map(|d| 1.0 / d)
                    .unwrap_or(59.94);
                let fidx = ((t * fps).round() as usize).min(rtmd.sample_count.saturating_sub(1) as usize);
                if self.video_rtmd_frame != Some(fidx) {
                    self.video_rtmd_frame = Some(fidx);
                    self.video_rtmd_sample = Mp4Metadata::read_rtmd_sample(vp, rtmd, fidx).ok();
                    changed = true;
                }
            }
            if matches!(p.state(), PlayerState::Failed(_))
                && self.video_remux_state == VideoRemuxState::Idle
                && let Some(vp) = asset.video_path.clone()
            {
                self.start_video_remux(asset.id, vp, asset.stem);
                changed = true;
            }
        }
        changed
    }

    pub fn jump_to_inp_record(&mut self, id: u32) {
        if let Some(filter_type) = self.inp_type_filter {
            let matches = self
                .card
                .as_ref()
                .and_then(|c| c.avf_inp.as_ref())
                .and_then(|db| db.records.get(&id))
                .is_some_and(|r| r.rec_type == filter_type);
            if !matches {
                self.inp_type_filter = None;
            }
        }
        self.selected_inp_id = Some(id);
        self.set_nav(NavSection::DbInp);
    }

    pub fn jump_to_prv_entry(&mut self, idx: usize) {
        self.selected_prv_idx = Some(idx);
        self.set_nav(NavSection::DbPrv);
    }

    pub fn drain_bg(&mut self) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.rx.try_recv() {
            changed = true;
            match msg {
                BgMessage::CardLoaded {
                    card_gen,
                    path,
                    result,
                } => {
                    if card_gen != self.card_gen {
                        continue;
                    }
                    match result {
                        Ok(card) => self.apply_loaded_card(path, *card),
                        Err(e) => {
                            self.loading_card = false;
                            self.card_path = None;
                            self.error_banner =
                                Some(format!("Failed to open {}: {e}", path.display()));
                            self.status_line = "Open failed".into();
                        }
                    }
                }
                BgMessage::ThumbLoaded {
                    card_gen,
                    asset_id,
                    pixels,
                    arw_meta,
                    histogram,
                } => {
                    if card_gen != self.card_gen || self.card.is_none() {
                        continue;
                    }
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
                BgMessage::PreviewLoaded {
                    card_gen,
                    key,
                    result,
                } => {
                    if card_gen != self.card_gen || self.card.is_none() {
                        continue;
                    }
                    self.pending_previews.remove(&key);
                    match result {
                        Ok((w, h, rgba, hist)) => {
                            self.previews.insert(
                                key,
                                CachedPreview {
                                    pixels: Pixels::from_rgba(w, h, rgba),
                                    width: w,
                                    height: h,
                                    histogram: *hist,
                                },
                            );
                        }
                        Err(e) => {
                            self.preview_errors.insert(key, e);
                        }
                    }
                }
                BgMessage::DrivesScanned { scan_gen, cards } => {
                    if scan_gen != self.drive_scan_gen {
                        continue;
                    }
                    self.scanning_drives = false;
                    self.detected_cards = cards;
                }
                BgMessage::VideoRemuxed {
                    card_gen,
                    req_id,
                    asset_id,
                    result,
                } => {
                    if card_gen != self.card_gen
                        || self.nav != NavSection::Viewer
                        || self.video_asset_id.as_deref() != Some(asset_id.as_str())
                        || self.video_remux_state != (VideoRemuxState::Remuxing { req_id })
                    {
                        continue;
                    }
                    match result {
                        Ok(temp_mp4) => {
                            let src = MediaSource::from(temp_mp4.to_string_lossy().into_owned());
                            let player = Player::new(src);
                            player.set_looping(true);
                            player.set_muted(true);
                            if let Some(w) = &self.waker {
                                player.set_waker(w.clone());
                            }
                            player.play();
                            self.video_player = Some(player);
                            self.video_filmstrip = None;
                            self.video_remux_state = VideoRemuxState::Remuxed {
                                note: "Audio remuxed to AAC in temp dir for Windows playback (original on card untouched)"
                                    .into(),
                            };
                        }
                        Err(e) => {
                            self.video_remux_state = VideoRemuxState::Failed { error: e };
                        }
                    }
                }
            }
        }
        changed
    }

    pub fn scan_detected_cards_async(&mut self) {
        if self.scanning_drives {
            return;
        }
        self.drive_scan_gen = self.drive_scan_gen.wrapping_add(1);
        let scan_gen = self.drive_scan_gen;
        self.scanning_drives = true;
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let cards = sony_card::detect_system_sony_cards();
            let _ = tx.send(BgMessage::DrivesScanned { scan_gen, cards });
            if let Some(w) = waker {
                w();
            }
        });
    }

    pub fn scan_detected_cards_sync(&mut self) {
        self.drive_scan_gen = self.drive_scan_gen.wrapping_add(1);
        self.scanning_drives = false;
        self.detected_cards = sony_card::detect_system_sony_cards();
    }

    pub fn close_card(&mut self) {
        self.card_gen = self.card_gen.wrapping_add(1);
        self.clear_card_session_state();
        self.set_nav(NavSection::Home);
        self.status_line = "Ready — open a Sony camera memory card folder".into();
    }

    pub fn clear_recent_cards(&mut self) {
        self.recent_cards.clear();
        if let Some(p) = default_recent_cards_path() {
            save_recent_cards_to(&p, &self.recent_cards);
        }
    }
}

type ThumbMetaLoad = (
    Option<(u32, u32, Vec<u8>)>,
    Option<ArwMetadata>,
    Option<RgbHistogram>,
);

fn load_asset_thumb_and_meta(
    raw_path: Option<&Path>,
    video_thumb_path: Option<&Path>,
) -> ThumbMetaLoad {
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
