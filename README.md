<div align="center">

<h1>α Sony Image DB Viewer</h1>

<p>
  <strong>A deep, strictly read-only Sony Alpha memory card &amp; binary database inspector built in Rust.</strong>
</p>

<p>
  <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024_Edition-000000?style=for-the-badge&logo=rust&logoColor=white" />
  <img alt="Forbid Unsafe Code" src="https://img.shields.io/badge/unsafe-forbid-2ea44f?style=for-the-badge" />
  <img alt="Read-Only" src="https://img.shields.io/badge/Card_Access-Read--Only-ff6b00?style=for-the-badge" />
  <img alt="Rune GUI" src="https://img.shields.io/badge/GUI-Rune-5b6cf9?style=for-the-badge" />
  <img alt="MIT License" src="https://img.shields.io/badge/License-MIT-blue?style=for-the-badge" />
</p>

<p>
  <a href="#-highlights">Highlights</a> •
  <a href="#-supported-sony-structures">Supported Formats</a> •
  <a href="#-getting-started">Getting Started</a> •
  <a href="#-controls--gestures">Controls &amp; Gestures</a> •
  <a href="#-architecture">Architecture</a> •
  <a href="#-testing">Testing</a>
</p>

</div>

---

> **Read-Only Safety Guarantee**  
> **Sony Image DB Viewer** never writes to, modifies, or creates files on your memory card or backup directory. Recent folder history is stored strictly in your local user profile, and optional `ffmpeg` XAVC S audio remuxing writes exclusively to an isolated OS temp file.

---

## ✨ Highlights

- **Complete Card Reconciliation** — Cross-links every Sony database (`AVIN0001.INP/.BNP`, `PRV00001.BIN`, `AVIN0001.INT`, `M4ROOT`, `AVCHD/BDMV`) against files on disk, flagging deleted paired JPEGs, missing RAWs, orphan files, UUID/UMID mismatches, and shadow DB sessions.
- **14-bit ARW2 RAW Pipeline** — Decodes embedded JPEG previews instantaneously or demosaics 14-bit Sony ARW2 RAW directly in pure safe Rust (`#![forbid(unsafe_code)]`), decrypts `SR2DataIFD` tags, and applies toggleable **Sony Color Matrix & DRO Tone LUT**, **Lens Correction** (`0x7032` vignetting, `0x7035` chromatic aberration, `0x7037` distortion with full-res bicubic resampling), and **White Balance presets**.
- **Native XAVC S Video & Telemetry** — Plays `MP4` clips with live `rtmd` KLV metadata sampling, ISO-BMFF box tree inspection, filmstrip thumbnails, and automatic `ffmpeg` LPCM → AAC temp-dir remux fallback for Windows Media Foundation playback.
- **Orientation-Aware Face Boxes** — Overlays Sony `0x0032` face detection bounding boxes aligned with EXIF orientation (`1`, `3`, `6`, `8`).
- **Fluid Desktop & Touch UX** — Built on [Rune](https://github.com/anomalyco/rune) with a Main Menu drive detector, drag-and-drop card opening, multi-pane Inspector, dark/light themes, pinch-to-zoom, 1:1 drag panning, swipe navigation, and edge-swipe drawer gestures.
- **Resilient State Machines** — Generation-guarded async loading, explicit `VideoRemuxState`, per-preview RGB histograms, atomic keyed remux caching, and one-click retry on decode/remux failures.

---

## 🗂 Supported Sony Structures

| Structure / File | What's Parsed &amp; Displayed |
| --- | --- |
| **`AVF_INFO/AVIN0001.INP` / `.BNP`** | Database header, UUID, timestamps &amp; timezone, mirror parity check, root dirs, slot pool, `0x0021` codec profiles, `0x0011` media records, `0x0024` bitmaps, `0x0032` face boxes, raw TLVs, and shadow/historical DB sessions. |
| **`AVF_INFO/PRV00001.BIN`** | Quick-index header, DB UUID cross-match, still/video summaries, primary index table (`36 B` entries), and lookup table (`12 B` entries) with one-click jumps to INP records. |
| **`AVF_INFO/AVIN0001.INT`** | Thumbnail pool geometry, allocated bitmap JPEG slots, and unallocated slack-space region signatures with one-click Hex Inspector jumps. |
| **`DCIM/*/*.ARW`** | TIFF/EXIF &amp; Sony MakerNote metadata, XMP ratings, embedded JPEG preview &amp; thumbnail extraction, 14-bit ARW2 decompression &amp; demosaic, decrypted SR2 color/tone/WB/lens profiles, and RGB histograms. |
| **`PRIVATE/M4ROOT/` (XAVC S)** | `MEDIAPRO.XML`, `STATUS.BIN`, clip sidecar XMLs (LTC table, device info, acquisition metadata), ISO-BMFF box tree, poster thumbnails, video playback, and live `rtmd` KLV telemetry. |
| **`PRIVATE/AVCHD/BDMV/`** | `INDEX.BDM` (`IDEX` extensions, maker/model IDs, device tags, BCD timestamps), `MOVIEOBJ.BDM`, and `CLIPINF` / `PLAYLIST` / `STREAM` inventory. |
| **Diagnostics Hex Inspector** | Raw byte hex viewer for any file on the card (`-512 B`, `+512 B`, `+64 KiB` paging with safe EOF clamping). |

---

## 🚀 Getting Started

### Prerequisites

- **Rust** toolchain supporting **Edition 2024** (`cargo`, `rustc`)
- **Optional:** [`ffmpeg`](https://ffmpeg.org/) on `PATH` if playing XAVC S clips with `twos` LPCM audio on Windows (used only to remux audio into an isolated temp MP4; card files remain untouched)

### Build &amp; Run

```bash
git clone https://github.com/misaalanshori/sony-viewer.git
cd sony-viewer

# Launch at the Main Menu (auto-detects mounted Sony cards & supports drag-and-drop)
cargo run --release -p sony-db-viewer

# Or open a specific Sony card / backup folder directly
cargo run --release -p sony-db-viewer -- "D:\"
```

### CLI Options

| Flag | Description |
| --- | --- |
| `<PATH>` | Open a Sony memory card root folder on launch |
| `--view=<name>` | Jump straight to a view: `home`, `overview`, `gallery`, `viewer`, `inp`, `prv`, `int`, `m4root`, `avchd`, `hex` |
| `--select=<stem>` | Pre-select an asset by stem (e.g., `--select=ISA07533`) |
| `--raw` | Start Lightbox in 14-bit ARW2 RAW decode mode |
| `--no-color-profile` | Disable Sony SR2 color matrix &amp; DRO tone LUT on startup |
| `--no-lens-profile` | Disable Sony SR2 lens profile corrections on startup |
| `--snap` | Synchronously preload drives/thumbnails/active preview before first frame (useful for headless snapshots) |

---

## ⌨️ Controls &amp; Gestures

### Keyboard Shortcuts (Lightbox / Video Player)

| Key | Action |
| --- | --- |
| `←` / `→` | Previous / Next asset |
| `Esc` | Reset zoom to Fit (when zoomed in) |
| `R` | Toggle **Embedded Preview JPEG** ↔ **14-bit ARW2 RAW** |
| `C` | Toggle **Sony SR2 Color Matrix &amp; DRO LUT** *(RAW mode)* |
| `L` | Toggle **Sony SR2 Lens Profile Correction** *(RAW mode)* |
| `W` | Cycle embedded **White Balance presets** *(RAW mode)* |
| `F` | Toggle **0x0032 Face Detection** boxes |
| `Space` | Play / Pause active video clip |

### Touchpad &amp; Touchscreen Gestures

| Context | Gesture | Action |
| --- | --- | --- |
| **Lightbox** | Pinch / Ctrl+wheel | Zoom smoothly (`100%` – `600%`) around pointer |
| **Lightbox** | Double-tap / smart magnify | Toggle Fit ↔ `250%` zoom |
| **Lightbox (zoomed)** | Drag / 2-finger scroll | 1:1 pan within clamped bounds |
| **Lightbox (fit)** | Horizontal swipe | Navigate Prev / Next asset (momentum-filtered) |
| **Media Gallery** | Pinch | Adjust grid column density (`2×` – `6×`) |
| **Media Gallery** | Double-tap / click selected | Open asset in Lightbox / Video Player |
| **App Window** | Left / Right edge swipe | Reveal closed Sidebar / Inspector drawer |
| **App Window** | Drag &amp; drop folder/file | Open Sony card root immediately |

---

## 🏗 Architecture

The repository is a two-crate Rust workspace with `#![forbid(unsafe_code)]` enforced everywhere:

```mermaid
flowchart LR
    Card["Sony Memory Card<br/>(read-only)"] --> Parser["sony-card<br/>Binary DB, ARW2/SR2, MP4/rtmd, AVCHD, Drive Detector"]
    Parser --> State["sony-db-viewer::state<br/>AppState, card_gen, VideoRemuxState, CachedPreview"]
    Workers["Background Threads<br/>(mpsc BgMessage)"] --> State
    State --> Views["Rune Views<br/>Home · Overview · Gallery · Viewer · DB Views · Hex · Inspector"]
```

- **[`crates/sony-card`](crates/sony-card)** — Pure parsing &amp; decoding library (`avf_inp`, `avf_prv`, `avf_int`, `m4root`, `avchd`, `mp4_meta`, `arw`, `arw2_raw`, `card`, `detect`, `types`). Zero GUI dependencies.
- **[`crates/sony-db-viewer`](crates/sony-db-viewer)** — Desktop/touch GUI powered by `rune` and `rune-kit` (`state.rs`, `theme.rs`, `views/*`).
- **[`docs/state-machines.md`](docs/state-machines.md)** — Full specification of the app's 5 explicit and 8 implicit state machines, invariants, Mermaid transition diagrams, and concurrency audit history.

---

## 🧪 Testing

The core test suite runs completely **offline** using synthetic Sony card and ARW2+SR2 fixtures (no physical SD card required):

```bash
# Run all unit, parser, and headless UI behavioral tests
cargo test --workspace

# Run Clippy strictly across all targets
cargo clippy --workspace --all-targets -- -D warnings
```

To additionally run the optional real-card integration checks against a mounted Sony card or backup directory, set `SONY_CARD_TEST_DIR`:

```bash
SONY_CARD_TEST_DIR="D:\" cargo test --workspace
```

---

## 📄 License

Distributed under the **MIT License**. See `Cargo.toml` for workspace metadata.
