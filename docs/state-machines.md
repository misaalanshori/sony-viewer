# Sony Image DB Viewer — State Machine Audit & Invariants

> **Initial baseline audited:** `HEAD` at `ade9c5d` (`crates/sony-db-viewer`)
> **Status:** **All 5 prioritized issues resolved** with deterministic offline regression tests and updated invariants below.

## 1. Overview

`sony-db-viewer` coordinates UI navigation, gallery filtering, asynchronous disk scanning, background image decoding, external video playback + FFmpeg remuxing, touchpad/touchscreen gestures, and raw hex inspection across a single `AppState` struct (`crates/sony-db-viewer/src/state.rs`) driven by:

- **UI events** (`views/*.rs` button/list/gesture handlers, `main.rs` `on_key`)
- **Periodic polling** (`main.rs` `poll`, waking every 50 ms while work is active)
- **Unordered multi-threaded background messages** (`BgMessage` via `std::sync::mpsc`, `state.rs`)

This document inventories **5 explicit** (including `VideoRemuxState`, promoted from implicit booleans/strings) and **8 implicit** state machines, specifies their verified post-fix invariants and transition tables, preserves the pre-fix confirmed findings with exact evidence, and records every resolution and regression test.

---

## 2. Explicit State Machines

### 2.1 Navigation (`NavSection`)
- **Source:** `state.rs` (`NavSection`, `AppState::set_nav`)
- **State variable:** `AppState::nav: NavSection`
- **States:** `Home | Overview | Gallery | Viewer | DbInp | DbPrv | DbInt | DbM4Root | DbAvchd | HexViewer`
- **Invariants (enforced):**
  1. `nav == Home` with `card == None` renders the standalone welcome screen without `SplitView` toolbar/sidebar (`views/mod.rs`).
  2. Leaving `Viewer` via `set_nav(target)` where `target != Viewer` calls `stop_video_player()`, pausing playback and resetting all video runtime fields so audio and 50 ms poll wakeups stop immediately.
  3. Any `error_banner` produced by a failed card open is visible regardless of `nav`: `Home` renders it inside the hero card (`views/home.rs`), and all non-Home views render the dismissible `global-error-banner` (`btn-dismiss-error`, `views/mod.rs`).

| Event / Trigger | From | Guard | To | Side Effects |
| --- | --- | --- | --- | --- |
| `AppState::new` | *(init)* | — | `Home` | sync loads `Some(p)` if provided (errors on missing/non-dir root) |
| CLI `--view=<name>` (`main.rs`) | `Home` | valid view name | matching `NavSection` | — |
| `apply_loaded_card` | any | `!card.assets.is_empty()` | `Gallery` | `selected_asset_idx = Some(0)` |
| `apply_loaded_card` | `Home \| Viewer` | `card.assets.is_empty()` | `Overview` | — |
| `close_card` | any | — | `Home` | increments `card_gen`, calls `clear_card_session_state()` |
| Sidebar row click (`views/mod.rs`) | any | — | `target` | `set_nav(target)` stops video if leaving `Viewer` |
| Gallery card click (selected) / double-press (`views/gallery.rs`) | `Gallery` | — | `Viewer` | `select_asset_idx(idx)` + `set_nav(Viewer)` |
| Home "Resume Card" (`views/home.rs`) | `Home` | card loaded | `Gallery` (if assets) else `Overview` | `set_nav(...)` |
| `jump_to_inp_record` (`state.rs`) | any | — | `DbInp` | clears conflicting `inp_type_filter`, sets `selected_inp_id`, `set_nav(DbInp)` |
| `jump_to_prv_entry` (`state.rs`) | any | — | `DbPrv` | sets `selected_prv_idx`, `set_nav(DbPrv)` |
| `open_hex_file` (`state.rs`) | any | — | `HexViewer` | reads slice (clamps offset within file size), `set_nav(HexViewer)` |
| Inspector "Open Lightbox / Play Video" (`views/inspector.rs`) | any | asset selected | `Viewer` | `set_nav(Viewer)` |
| Viewer "← Gallery" / "Back to Gallery" (`views/viewer.rs`) | `Viewer` | — | `Gallery` | `set_nav(Gallery)` stops video |

---

### 2.2 Gallery Filter & Sort (`MediaFilter`, `SortOrder`)
- **Source:** `state.rs`, `views/gallery.rs`
- **State variables:** `media_filter: MediaFilter`, `sort_order: SortOrder`, `lens_filter: Option<String>`, `search: TextEdit`
- **States:**
  - `MediaFilter`: `All | Stills | Video | HasFaces | DeletedJpg`
  - `SortOrder`: `DisplayIndex → Timestamp → Filename → SizeDesc → IsoDesc → DisplayIndex` (cyclic via `next()`)
- **Invariants (enforced):**
  1. `clear_card_session_state()` (called on both `close_card` and `load_card_sync_or_async`) resets `media_filter = All`, `lens_filter = None`, and `search = ""`.
  2. `filtered_asset_indices()` always returns in-bounds indices `< card.assets.len()`.

| Event / Trigger | From | Guard | To | Side Effects |
| --- | --- | --- | --- | --- |
| Filter button (`views/gallery.rs`) | any `MediaFilter` | — | selected `MediaFilter` | — |
| Sort button (`views/gallery.rs`) | `s` | — | `s.next()` | cyclic |
| Lens pill (`views/gallery.rs`) | any | — | `None` or `Some(lens)` | — |
| `clear_card_session_state()` | any | — | `All`, `lens = None`, `search = ""` | — |

---

### 2.3 Lightbox Decode Mode & RAW Develop Profile (`DecodeMode`, `RawDevelopOptions`)
- **Source:** `state.rs`, `main.rs`, `views/viewer.rs`
- **State variables:** `decode_mode: DecodeMode`, `raw_opts: RawDevelopOptions` (`apply_sony_color_profile`, `apply_lens_profile`, `wb_preset: WbPresetChoice`)
- **States:** `EmbeddedPreview | Arw2Raw14Bit`
- **Invariants (enforced):**
  1. Every distinct `(decode_mode, raw_opts)` combination produces a distinct `preview_cache_key`.
  2. `active_histogram(asset_id)` returns the histogram stored inside `previews[preview_cache_key(asset_id)]`, falling back to `histograms[asset_id]` (thumbnail-level histogram) when the active preview key is not yet decoded.

| Event / Trigger | From | Guard | To | Side Effects |
| --- | --- | --- | --- | --- |
| `R` key / Decode toggle | `EmbeddedPreview` ↔ `Arw2Raw14Bit` | — | toggled mode | `ensure_selected_preview()` |
| `C` key / color button | `Arw2Raw14Bit` | in RAW mode | flips `apply_sony_color_profile` | requests preview for new key |
| `L` key / lens button | `Arw2Raw14Bit` | in RAW mode | flips `apply_lens_profile` | requests preview for new key |
| `W` key / WB button | `Arw2Raw14Bit` | in RAW mode | `wb_preset.next()` | requests preview for new key |

---

### 2.4 Video Remux State (`VideoRemuxState`, promoted from implicit fields)
- **Source:** `state.rs` (`VideoRemuxState`, `video_remux_seq`, `remux_temp_path`, `retry_video_remux`)
- **States:** `Idle | Remuxing { req_id: u64 } | Remuxed { note: String } | Failed { error: String }`
- **Invariants (enforced):**
  1. Every remux spawn increments `video_remux_seq` and embeds `(card_gen, req_id, asset_id)` in `BgMessage::VideoRemuxed`.
  2. `drain_bg()` accepts `BgMessage::VideoRemuxed` **only** when `card_gen == self.card_gen && nav == NavSection::Viewer && video_asset_id == Some(asset_id) && video_remux_state == Remuxing { req_id }`. Stale messages are dropped without altering `video_remux_state`.
  3. Temp output path `remux_temp_path(src_path, stem)` hashes `(canonical_path, file_size, mtime_nanos)` with 64-bit FNV-1a (eliminating cross-card `C0001` collisions) and writes atomically via `.part.{pid}.{req_id}.mp4` → rename.
  4. `Failed` exposes an explicit retry transition via `retry_video_remux()` (`btn-retry-remux` in `views/viewer.rs`).

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Remuxing: PlayerState::Failed(_)
    Remuxing --> Remuxed: VideoRemuxed(Ok) [card_gen, req_id, asset_id, Viewer match]
    Remuxing --> Failed: VideoRemuxed(Err) [card_gen, req_id, asset_id, Viewer match]
    Remuxing --> Remuxing: stale VideoRemuxed [ignored]
    Failed --> Remuxing: retry_video_remux()
    Remuxing --> Idle: stop_video_player() / set_nav(!Viewer) / select other asset
    Remuxed --> Idle: stop_video_player() / set_nav(!Viewer) / select other asset
```

---

### 2.5 External Video Player State (`rune::PlayerState`)
- **Source:** `views/viewer.rs`, `state.rs`
- **States (external):** `Idle | Loading | Playing | Ready | Ended | Failed(String)`
- **Observed transitions:**
  - `PlayerState::Failed(_)` while `video_remux_state == VideoRemuxState::Idle` triggers `start_video_remux(...)`.
  - `Space` key in `main.rs` toggles play/pause only when `selected_asset()` is a video and `video_asset_id == Some(asset.id)`.

---

## 3. Implicit State Machines

### 3.1 Card Session Lifecycle
- **Source:** `state.rs` (`card_gen`, `card_path`, `card`, `loading_card`, `error_banner`, `clear_card_session_state`, `load_card_sync_or_async`, `close_card`)
- **Logical states:** `Empty | Loading(card_gen, path) | Loaded(card_gen, card) | Error(msg)`

```mermaid
stateDiagram-v2
    [*] --> Empty
    Empty --> Loading: load_card_async(path) [card_gen += 1]
    Empty --> Loaded: load_card_sync(Ok) [card_gen += 1]
    Empty --> Error: load_card_sync(Err) [card_gen += 1, card_path = None]
    Loading --> Loaded: CardLoaded(Ok) [card_gen matches]
    Loading --> Error: CardLoaded(Err) [card_gen matches, card_path = None]
    Loading --> Loading: stale CardLoaded [card_gen mismatch -> ignored]
    Loaded --> Loading: load_card_async(B) [card_gen += 1, clears A first]
    Loaded --> Empty: close_card() [card_gen += 1, clears all]
    Error --> Loading: load_card_async(C) [card_gen += 1]
    Error --> Empty: close_card() [card_gen += 1]
```

- **Invariants (enforced):**
  1. `loading_card == true` ⇒ `card.is_none()` and `card_path.is_some()`.
  2. `card.is_none()` ⇒ all per-card caches, video state, hex state, `selected_asset_idx`, and `gallery_pinch_accum` are empty/reset.
  3. `card.is_some()` ⇒ `card_path == Some(card.root)`.
  4. `CardLoaded`, `ThumbLoaded`, `PreviewLoaded`, and `VideoRemuxed` are ignored if `card_gen != self.card_gen`.
  5. `SonyCard::open(root)` verifies `std::fs::metadata(root)?.is_dir()`, returning `Err` for missing paths or non-directory files.

---

### 3.2 Thumbnail Background Loader & Cache
- **Source:** `state.rs` (`thumbs`, `arw_metas`, `histograms`, `pending_thumbs`, `failed_thumbs`, `retry_failed_thumbs`)
- **Per-asset states:** `NotLoaded | Pending | Loaded | Failed`
- **Invariants (enforced):**
  1. `thumbs`, `pending_thumbs`, and `failed_thumbs` are pairwise disjoint per `asset_id`.
  2. `ThumbLoaded` is ignored unless `card_gen == self.card_gen && self.card.is_some()`.
  3. `Failed` exposes a user-facing retry transition via `retry_failed_thumbs()` (`btn-retry-thumbs` in `views/gallery.rs`).

```mermaid
stateDiagram-v2
    [*] --> NotLoaded
    NotLoaded --> Pending: request_missing_thumbs()
    Pending --> Loaded: ThumbLoaded(Some pixels) [card_gen matches]
    Pending --> Failed: ThumbLoaded(None) [card_gen matches]
    Failed --> NotLoaded: retry_failed_thumbs()
```

---

### 3.3 Preview / 14-bit RAW Decode Loader & Cache
- **Source:** `state.rs` (`CachedPreview`, `previews`, `pending_previews`, `preview_errors`, `active_histogram`, `retry_selected_preview`)
- **Per-key states:** `NotLoaded | Pending | Loaded(CachedPreview) | Failed(err)`
- **Invariants (enforced):**
  1. `previews`, `pending_previews`, and `preview_errors` are pairwise disjoint per `key`.
  2. `PreviewLoaded` is ignored unless `card_gen == self.card_gen && self.card.is_some()`.
  3. Each `CachedPreview` stores its own `RgbHistogram`; `PreviewLoaded` never overwrites `self.histograms[asset_id]`.
  4. `Failed` exposes a user-facing retry transition via `retry_selected_preview()` (`btn-retry-preview` in `views/viewer.rs`).

```mermaid
stateDiagram-v2
    [*] --> NotLoaded
    NotLoaded --> Pending: ensure_selected_preview()
    Pending --> Loaded: PreviewLoaded(Ok) [card_gen matches]
    Pending --> Failed: PreviewLoaded(Err) [card_gen matches]
    Failed --> Pending: retry_selected_preview()
```

---

### 3.4 Drive Volume Scanner
- **Source:** `state.rs` (`scanning_drives`, `drive_scan_gen`, `detected_cards`, `BgMessage::DrivesScanned { scan_gen, cards }`)
- **States:** `Idle | Scanning(drive_scan_gen)`
- **Invariants (enforced):**
  1. Both `scan_detected_cards_async()` and `scan_detected_cards_sync()` increment `drive_scan_gen`.
  2. `drain_bg()` ignores `DrivesScanned` unless `scan_gen == self.drive_scan_gen`.

---

### 3.5 Lightbox Zoom / Pan / Swipe Gesture Machine
- **Source:** `state.rs`, `views/viewer.rs`
- **State variables:** `zoom`, `pan`, `lightbox_stage_size`, `lightbox_swipe_accum`, `lightbox_swipe_triggered`, `lightbox_dragging_pan`
- **States:** `Fit (zoom == 1.0, pan == (0,0)) | Zoomed (1.0 < zoom <= 6.0, clamped pan)`
- **Invariants (enforced):**
  1. `zoom == 1.0` ⇒ `pan == (0.0, 0.0)`.
  2. All values finite; `pan` clamped within bounds derived from `zoom` and `lightbox_stage_size`.
  3. Switching to a different asset via `select_asset_idx` (used by Prev/Next, Gallery, M4ROOT, `select_by_stem`) calls `lightbox_reset_view()` and `stop_video_player()`.
  4. Drag panning tracks `lightbox_dragging_pan` set on `Phase::Down` only when `zoom > 1.0`, so zooming mid-drag never applies an unseeded `d.data_xy()`.

---

### 3.6 Gallery Density Pinch Machine
- **Source:** `state.rs`, `views/gallery.rs`
- **State variables:** `gallery_cols: usize` (clamped `2..=6`), `gallery_pinch_accum: f32`
- **Invariants (enforced):**
  1. `2 <= gallery_cols <= 6`.
  2. `gallery_pinch_accum` resets on `GesturePhase::Began`, `GesturePhase::Ended`, `close_card()`, and `load_card_sync_or_async()`.

---

### 3.7 Hex Inspector File & Offset Machine
- **Source:** `state.rs` (`open_hex_file`, `step_hex_offset`), `views/overview.rs`
- **State variables:** `hex_file_path`, `hex_file_label`, `hex_offset`, `hex_slice`, `hex_error`
- **States:** `Empty | Loaded(slice) | Error(msg)`
- **Invariants (enforced):**
  1. `Loaded` ⇒ `hex_file_path.is_some()` and `hex_error.is_none()`.
  2. When `total_size > 0` and `offset >= total_size`, `open_hex_file` clamps `hex_offset = total_size.saturating_sub(16) & !15` and re-reads the slice.
  3. `step_hex_offset` without an open file is a no-op.

---

### 3.8 Cross-Pane Selection & DB Jump State
- **Source:** `state.rs` (`select_asset_idx`, `jump_to_inp_record`, `jump_to_prv_entry`), `views/db_inp.rs`, `views/gallery.rs`, `views/db_m4root.rs`
- **State variables:** `selected_asset_idx`, `inp_type_filter`, `selected_inp_id`, `selected_prv_idx`
- **Invariants (enforced):**
  1. `selected_asset_idx` is always `None` when `card == None`, and `< card.assets.len()` when `Some`.
  2. `jump_to_inp_record(id)` clears a conflicting `inp_type_filter` so the target record is visible in the filtered list; INP detail jump buttons (`RAW #`, `JPG #`, `Faces #`) all route through `jump_to_inp_record`.
  3. Asset selection changes flow through `select_asset_idx(idx)`, resetting Lightbox view and stopping any active video player.

---

## 4. Confirmed Audit Findings & Issue Tracker

### Issue 1 — **P0**: Unversioned Card Session Lifecycle, Split-Brain Load State, Cross-Card Cache Poisoning, & Hidden Error Banner
- **Status:** **Resolved** (`e0d7c00`)
- **Pre-fix evidence (at `ade9c5d`):** Unversioned `CardLoaded`/`ThumbLoaded`/`PreviewLoaded` allowed resurrecting closed cards and cross-card cache poisoning; `load_card_sync_or_async` left old `self.card` alive; `error_banner` was hidden outside `Home`/`Overview`; `AppState::new(Some(nonexistent))` left a phantom `card_path`; and `SonyCard::open` (`crates/sony-card/src/card.rs:127`) returned `Ok(empty card)` for nonexistent paths or regular files.
- **Fix applied:** Added monotonic `card_gen: u64` on `AppState` and session-scoped `BgMessage` variants; extracted `clear_card_session_state()` called by both `load_card_sync_or_async` and `close_card`; cleared `card_path` on open error; routed any `Some(initial_path)` through `load_card_sync_or_async(p, false)` in `AppState::new`; added shared dismissible `global-error-banner` (`btn-dismiss-error`) in `views/mod.rs` for non-Home views; and added `std::fs::metadata(root)?.is_dir()` check in `SonyCard::open`.
- **Regression tests:** `rejects_nonexistent_and_non_directory_root` (`sony-card`), `stale_card_loaded_after_close_does_not_resurrect_card`, `out_of_order_card_loaded_does_not_overwrite_newer_card_or_error`, `stale_thumb_and_preview_messages_cannot_poison_new_card_or_closed_state`, `failed_open_clears_old_card_and_shows_error_in_non_home_views`, `app_state_new_with_nonexistent_path_surfaces_error_and_clears_card_path`.

### Issue 2 — **P0/P1**: Video Player Zombie Playback, Stringly-Typed/Racy FFmpeg Remux State, & Cross-Card Temp Collision
- **Status:** **Resolved** (`68a1977`)
- **Pre-fix evidence (at `ade9c5d`):** `self.video_remuxing = false` cleared before checking `video_asset_id`; temp path collided across cards on stem `C0001`; `video_remuxed_note.is_none()` acted as state guard; leaving `Viewer` or selecting a still left `video_player` alive; and `VideoRemuxed(Ok)` started playback while `nav != Viewer`.
- **Fix applied:** Replaced `(video_remuxing, video_remuxed_note)` with explicit `VideoRemuxState` + `video_remux_seq: u64`; guarded `VideoRemuxed` in `drain_bg()` by `(card_gen, req_id, asset_id, nav == Viewer)`; added `stop_video_player()` and `set_nav()` across all views/state/main; keyed temp output via `remux_temp_path()` (FNV-1a hash of canonical path + len + mtime nanos) with atomic `.part.{pid}.{req_id}.mp4` → rename; added `retry_video_remux()` + `btn-retry-remux`; and gated `Space` shortcut on the active video asset.
- **Regression tests:** `stale_video_remux_result_does_not_clear_active_remux_state`, `video_remux_arriving_outside_viewer_does_not_start_playback`, `leaving_viewer_or_selecting_still_tears_down_video_state`, `remux_temp_path_distinguishes_same_stem_across_cards`, `retry_video_remux_transitions_from_failed`.

### Issue 3 — **P1**: Out-of-Order Preview/Histogram Desync & Permanent Non-Retryable Decode Failures
- **Status:** **Resolved** (`b035307`)
- **Pre-fix evidence (at `ade9c5d`):** Concurrent `PreviewLoaded` messages overwrote shared `histograms[asset_id]` regardless of active `preview_cache_key`, and `failed_thumbs`/`preview_errors` had no retry transition.
- **Fix applied:** Replaced `previews` tuple with `CachedPreview { pixels, width, height, histogram }`; stopped `PreviewLoaded`/`preload_selected_preview_sync` from overwriting `self.histograms`; added `active_histogram(&asset_id)` (used by `views/inspector.rs`); and added `retry_selected_preview()` (`btn-retry-preview` in `views/viewer.rs`) and `retry_failed_thumbs()` (`btn-retry-thumbs` in `views/gallery.rs`).
- **Regression tests:** `out_of_order_preview_loaded_does_not_overwrite_active_histogram`, `retry_selected_preview_and_failed_thumbs_clear_error_states`.

### Issue 4 — **P1/P2**: Unversioned Drive Scanner Race
- **Status:** **Resolved** (`b035307`)
- **Pre-fix evidence (at `ade9c5d`):** Stale `BgMessage::DrivesScanned` overwrote newer sync/async scan results and cleared `scanning_drives`.
- **Fix applied:** Added monotonic `drive_scan_gen: u64` on `AppState` and changed `BgMessage::DrivesScanned` to `{ scan_gen, cards }`, dropping stale completions in `drain_bg()`.
- **Regression tests:** `stale_drive_scan_cannot_overwrite_newer_scan`.

### Issue 5 — **P2**: Selection, Gesture, DB-Filter, & Hex Offset Hygiene
- **Status:** **Resolved** (Issue 5 commit)
- **Pre-fix evidence (at `ade9c5d`):** Gallery/M4ROOT/`select_by_stem` leaked Lightbox zoom/pan/swipe and video playback; `gallery_pinch_accum` wasn't reset on close/reload; `jump_to_inp_record` left conflicting `inp_type_filter` active; `open_hex_file` accepted `offset >= total_size` without clamping; and `on_drag` read unseeded `d.data_xy()` when zooming mid-drag.
- **Fix applied:** Added centralized `select_asset_idx(idx)` calling `lightbox_reset_view()` and `stop_video_player()` (routing `step_selected_asset`, `select_by_stem`, Gallery, and M4ROOT through it); reset `gallery_pinch_accum` in `clear_card_session_state()`; cleared conflicting `inp_type_filter` in `jump_to_inp_record` (routing INP detail links through it); clamped `open_hex_file` offset inside `total_size` (16-byte row aligned) and called `set_nav(NavSection::HexViewer)`; and guarded Lightbox drag pan with `lightbox_dragging_pan`.
- **Regression tests:** `selecting_different_asset_resets_lightbox_zoom_pan_and_stops_video`, `close_and_reload_reset_gallery_pinch_accum`, `jump_to_inp_record_clears_conflicting_type_filter`, `open_hex_file_clamps_offset_within_file_size_and_step_without_file_is_noop`, `lightbox_drag_started_at_zoom_1_does_not_jump_pan_if_zoomed_mid_drag`.
