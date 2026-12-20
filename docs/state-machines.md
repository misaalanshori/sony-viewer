# Sony Image DB Viewer — State Machine Audit & Invariants

> **Baseline audited:** `HEAD` at `ade9c5d` (`crates/sony-db-viewer`)
> **Status:** Pre-fix audit documented below. Each issue will be updated to **Resolved** with its fix commit and regression tests as patches land.

## 1. Overview

`sony-db-viewer` coordinates UI navigation, gallery filtering, asynchronous disk scanning, background image decoding, external video playback + FFmpeg remuxing, touchpad/touchscreen gestures, and raw hex inspection across a single `AppState` struct (`crates/sony-db-viewer/src/state.rs:217-279`) driven by:

- **UI events** (`views/*.rs` button/list/gesture handlers, `main.rs:94-134` `on_key`)
- **Periodic polling** (`main.rs:71-92` `poll`, waking every 50 ms while work is active)
- **Unordered multi-threaded background messages** (`BgMessage` via `std::sync::mpsc`, `state.rs:129-149`)

This document inventories **4 explicit** and **9 implicit** state machines, specifies their intended invariants and transition tables, documents **confirmed reachable invalid states and illegal transitions** (including concurrency, out-of-order delivery, cross-card collisions, and retry dead-ends), and prioritizes fixes into 5 grouped issues.

---

## 2. Explicit State Machines

### 2.1 Navigation (`NavSection`)
- **Source:** `state.rs:12-41`
- **State variable:** `AppState::nav: NavSection`
- **States:** `Home | Overview | Gallery | Viewer | DbInp | DbPrv | DbInt | DbM4Root | DbAvchd | HexViewer`
- **Intended invariants:**
  1. `nav == Home` with `card == None` renders the standalone welcome screen without `SplitView` toolbar/sidebar (`views/mod.rs:85-95`).
  2. Leaving `Viewer` must pause/tear down any active video player so audio and 50 ms poll wakeups stop immediately. *(Violated — see Issue 2.)*
  3. Any `error_banner` produced by a failed card open must be visible regardless of `nav`. *(Violated — see Issue 1.)*

| Event / Trigger | From | Guard | To | Side Effects |
| --- | --- | --- | --- | --- |
| `AppState::new` | *(init)* | — | `Home` | `card = None` or sync load |
| CLI `--view=<name>` (`main.rs:22-35`) | `Home` | valid view name | matching `NavSection` | None (even if `card == None`) |
| `apply_loaded_card` (`state.rs:419-424`) | any | `!card.assets.is_empty()` | `Gallery` | `selected_asset_idx = Some(0)` |
| `apply_loaded_card` (`state.rs:422-424`) | `Home` | `card.assets.is_empty()` | `Overview` | — |
| `close_card` (`state.rs:1143`) | any | — | `Home` | clears session state |
| Sidebar row click (`views/mod.rs:152`) | any | — | `target` | *(bug: does not stop video)* |
| Gallery card click (selected) / double-press (`views/gallery.rs:227-236`) | `Gallery` | — | `Viewer` | selects `idx` *(bug: does not reset zoom/pan/video)* |
| Home "Resume Card" (`views/home.rs:174-180`) | `Home` | card loaded | `Gallery` (if assets) else `Overview` | — |
| `jump_to_inp_record` (`state.rs:991-994`) | any | — | `DbInp` | sets `selected_inp_id` *(bug: doesn't clear conflicting filter)* |
| `jump_to_prv_entry` (`state.rs:996-999`) | any | — | `DbPrv` | sets `selected_prv_idx` |
| `open_hex_file` (`state.rs:615-630`) | any | — | `HexViewer` | reads slice |
| Inspector "Open Lightbox / Play Video" (`views/inspector.rs:71`) | any | asset selected | `Viewer` | — |
| Viewer "← Gallery" / "Back to Gallery" (`views/viewer.rs:27, 58`) | `Viewer` | — | `Gallery` | *(bug: does not stop video)* |

---

### 2.2 Gallery Filter & Sort (`MediaFilter`, `SortOrder`)
- **Source:** `state.rs:43-81`, `views/gallery.rs:23-128`
- **State variables:** `media_filter: MediaFilter`, `sort_order: SortOrder`, `lens_filter: Option<String>`, `search: TextEdit`
- **States:**
  - `MediaFilter`: `All | Stills | Video | HasFaces | DeletedJpg`
  - `SortOrder`: `DisplayIndex → Timestamp → Filename → SizeDesc → IsoDesc → DisplayIndex` (cyclic via `next()`)
- **Intended invariants:**
  1. Changing/closing cards resets `lens_filter` (and `close_card` resets `media_filter` and `search`).
  2. `filtered_asset_indices()` always returns in-bounds indices `< card.assets.len()`.

| Event / Trigger | From | Guard | To | Side Effects |
| --- | --- | --- | --- | --- |
| Filter button (`views/gallery.rs:32`) | any `MediaFilter` | — | selected `MediaFilter` | — |
| Sort button (`views/gallery.rs:85`) | `s` | — | `s.next()` | cyclic |
| Lens pill (`views/gallery.rs:107, 121`) | any | — | `None` or `Some(lens)` | — |
| `close_card` (`state.rs:1112-1114`) | any | — | `All`, `lens = None`, `search = ""` | — |

---

### 2.3 Lightbox Decode Mode & RAW Develop Profile (`DecodeMode`, `RawDevelopOptions`)
- **Source:** `state.rs:83-87, 245-246, 749-759`, `main.rs:102-120`, `views/viewer.rs:89-108`
- **State variables:** `decode_mode: DecodeMode`, `raw_opts: RawDevelopOptions` (`apply_sony_color_profile`, `apply_lens_profile`, `wb_preset: WbPresetChoice`)
- **States:** `EmbeddedPreview | Arw2Raw14Bit`
- **Intended invariants:**
  1. Every distinct `(decode_mode, raw_opts)` combination produces a distinct `preview_cache_key`.
  2. The displayed RGB histogram in Inspector must correspond to the active `preview_cache_key` (falling back to thumbnail histogram when no preview is decoded yet). *(Violated — see Issue 3.)*

| Event / Trigger | From | Guard | To | Side Effects |
| --- | --- | --- | --- | --- |
| `R` key / Decode toggle (`main.rs:102-108`, `views/viewer.rs:100-105`) | `EmbeddedPreview` ↔ `Arw2Raw14Bit` | — | toggled mode | `ensure_selected_preview()` (on key) / next `poll` (on button) |
| `C` key / color button (`main.rs:109-112`) | `Arw2Raw14Bit` | in RAW mode | flips `apply_sony_color_profile` | requests preview for new key |
| `L` key / lens button (`main.rs:113-116`) | `Arw2Raw14Bit` | in RAW mode | flips `apply_lens_profile` | requests preview for new key |
| `W` key / WB button (`main.rs:117-120`) | `Arw2Raw14Bit` | in RAW mode | `wb_preset.next()` | requests preview for new key |

---

### 2.4 External Video Player State (`rune::PlayerState`)
- **Source:** `views/viewer.rs:543-570`, `state.rs:850-856, 979-986`
- **States (external):** `Idle | Loading | Playing | Ready | Ended | Failed(String)`
- **Observed transitions:**
  - `PlayerState::Failed(_)` triggers fallback FFmpeg audio remux (intended once per asset attempt, but currently guarded by stringly-typed `video_remuxed_note.is_none()` — see Issue 2).

---

## 3. Implicit State Machines

### 3.1 Card Session Lifecycle
- **Source:** `state.rs:221-229, 282-441, 1006-1013, 1106-1145`, `main.rs:71-75`
- **State variables:** `(card_path, card, loading_card, error_banner, nav)` + async `BgMessage::CardLoaded`
- **Logical states:** `Empty | Loading(path) | Loaded(card) | Error(msg)`

```mermaid
stateDiagram-v2
    [*] --> Empty
    Empty --> Loading: load_card_async(path)
    Empty --> Loaded: load_card_sync(Ok)
    Empty --> Error: load_card_sync(Err)
    Loading --> Loaded: CardLoaded(Ok)
    Loading --> Error: CardLoaded(Err)
    Loaded --> Loading: load_card_async(B) [BUG: card A NOT cleared!]
    Loaded --> Empty: close_card()
    Loading --> Loaded: stale CardLoaded(A) [BUG: resurrects after close/B!]
    Error --> Loading: load_card_async(C)
    Error --> Empty: close_card()
```

- **Intended invariants:**
  1. `loading_card == true` ⇒ `card.is_none()` and `card_path.is_some()`. *(Violated — `load_card_sync_or_async` leaves old `self.card` populated!)*
  2. `card.is_none()` ⇒ all per-card caches, video state, hex state, and `selected_asset_idx` are empty/none. *(Violated — stale `BgMessage`s arrive after `close_card()`.)*
  3. `card.is_some()` ⇒ `card_path == Some(card.root)`. *(Violated when opening Card B asynchronously or failing to open Card B while Card A is loaded!)*
  4. An async `CardLoaded` / `ThumbLoaded` / `PreviewLoaded` / `VideoRemuxed` only mutates state if it belongs to the active card session generation. *(Violated — no `card_gen` exists!)*
  5. `AppState::new(Some(nonexistent))` either reports an error with `card_path = None` or does not retain a phantom `card_path`. *(Violated at `state.rs:289, 343-347`.)*

| Event / Trigger | From | Guard | To | Side Effects / Bug |
| --- | --- | --- | --- | --- |
| `AppState::new(Some(missing))` | *(init)* | `!p.exists()` | `card_path=Some(missing), card=None, err=None` | **BUG:** phantom `card_path`, no error |
| `load_card_sync_or_async(B, true)` | `Loaded(A)` | — | `card_path=Some(B), card=Some(A), loading=true` | **BUG:** split-brain; `poll` keeps spawning thumbs for A |
| `load_card_sync_or_async(B, false)` fails | `Loaded(A)` | `Err(e)` | `card_path=Some(B), card=Some(A), err=Some(e)` | **BUG:** A stays alive with B's path & error |
| `BgMessage::CardLoaded { A, Ok }` | `Empty` or `Loaded(B)` | *(none!)* | `Loaded(A)` | **BUG:** resurrects closed card or overwrites B |
| `BgMessage::CardLoaded { A, Err }` | `Loading(B)` or `Loaded(B)` | *(none!)* | `loading=false, err=Some(A's err)` | **BUG:** cancels B's loading indicator & injects A's error |
| `close_card()` | any | — | `Empty`, `nav=Home` | *(bug: does not invalidate in-flight threads or reset `gallery_pinch_accum`)* |

---

### 3.2 Thumbnail Background Loader & Cache
- **Source:** `state.rs:239-243, 539-613, 1014-1033`
- **State variables:** per-`asset_id` sets/maps: `(thumbs, arw_metas, histograms, pending_thumbs, failed_thumbs)`
- **Per-asset states:** `NotLoaded | Pending | Loaded | Failed`
- **Intended invariants:**
  1. Sets `thumbs`, `pending_thumbs`, and `failed_thumbs` are pairwise disjoint per `asset_id`.
  2. Messages belong strictly to the active `card_gen` (Sony cards reuse IDs like `still-ISA07532`, `vid-C0001`). *(Violated — see Issue 1.)*
  3. `Failed` must have a retry transition instead of being permanently stuck until card reopen. *(Violated — see Issue 3.)*

```mermaid
stateDiagram-v2
    [*] --> NotLoaded
    NotLoaded --> Pending: request_missing_thumbs()
    Pending --> Loaded: ThumbLoaded(Some pixels)
    Pending --> Failed: ThumbLoaded(None)
    Failed --> Failed: request_missing_thumbs() [stuck — no retry!]
```

| Event / Trigger | From | Guard | To | Side Effects / Bug |
| --- | --- | --- | --- | --- |
| `request_missing_thumbs()` | `NotLoaded` | `pending.len() < 6` (batch cap 8) | `Pending` | spawns thread |
| `ThumbLoaded(Some)` | `Pending` (or *any*!) | *(no `card_gen` check!)* | `Loaded` | **BUG:** poisons new card or closed state |
| `ThumbLoaded(None)` | `Pending` (or *any*!) | *(no `card_gen` check!)* | `Failed` | **BUG:** permanent stuck state; no retry |

---

### 3.3 Preview / 14-bit RAW Decode Loader & Cache
- **Source:** `state.rs:253-255, 749-840, 1034-1049`, `views/viewer.rs:39-44, 232-253`
- **State variables:** per-`key` maps/sets: `(previews, pending_previews, preview_errors)` plus shared per-`asset_id` `histograms`
- **Per-key states:** `NotLoaded | Pending | Loaded | Failed`

```mermaid
stateDiagram-v2
    [*] --> NotLoaded
    NotLoaded --> Pending: ensure_selected_preview()
    Pending --> Loaded: PreviewLoaded(Ok)
    Pending --> Failed: PreviewLoaded(Err)
    Failed --> Failed: ensure_selected_preview() [stuck — no retry!]
```

- **Intended invariants:**
  1. `previews`, `pending_previews`, and `preview_errors` are pairwise disjoint per `key`.
  2. `PreviewLoaded` only inserts for the active `card_gen` and `card.is_some()`. *(Violated — Issue 1.)*
  3. Inspector histogram always reflects the currently selected `preview_cache_key` (or thumbnail fallback). *(Violated — Issue 3.)*
  4. `Failed` exposes a user-facing Retry transition. *(Violated — Issue 3.)*

| Event / Trigger | From | Guard | To | Side Effects / Bug |
| --- | --- | --- | --- | --- |
| `ensure_selected_preview()` | `NotLoaded` | still photo with `raw_path` | `Pending` | spawns decode thread |
| `PreviewLoaded(Ok)` | `Pending` | *(no `card_gen` check!)* | `Loaded` | **BUG:** unconditionally overwrites `histograms[asset_id]` even for stale mode/profile |
| `PreviewLoaded(Err)` | `Pending` | *(no `card_gen` check!)* | `Failed` | **BUG:** permanently stuck; no Retry button in `viewer.rs:232-238` |
| Mode switch to cached key | `Loaded` | key already in `previews` | `Loaded` | **BUG:** `histograms[asset_id]` still holds previous mode's histogram |

---

### 3.4 Video Player & FFmpeg Audio Remux Lifecycle
- **Source:** `state.rs:257-264, 842-989, 1054-1079`, `main.rs:76-88, 122-129`, `views/viewer.rs:530-620`
- **State variables:** `video_asset_id`, `video_player`, `video_filmstrip`, `video_remuxing: bool`, `video_remuxed_note: Option<String>`, `video_last_time`, `video_rtmd_sample`, `video_rtmd_frame`
- **Implicit remux states:**
  - `Idle`: `!video_remuxing && video_remuxed_note.is_none()`
  - `Remuxing`: `video_remuxing == true`
  - `Done/Failed`: `!video_remuxing && video_remuxed_note.is_some()` *(conflates UI status text with control state!)*

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Remuxing: PlayerState::Failed(_)
    Remuxing --> DoneOrFailed: VideoRemuxed(match)
    Remuxing --> Idle: stale VideoRemuxed(other clip) [BUG: clears flag early!]
    Idle --> Remuxing: poll spawns DUPLICATE ffmpeg!
```

- **Intended invariants:**
  1. Only one active remux per `(card_gen, req_id, asset_id)`; stale messages never clear `Remuxing`. *(Violated at `state.rs:1055`!)*
  2. Remux output temp path uniquely identifies the source video across cards (never collides on stem `C0001`), and writes are atomic (`.tmp` → rename). *(Violated at `state.rs:888-909`!)*
  3. `video_player` is paused and cleared whenever leaving `Viewer` or selecting a non-video asset. *(Violated — zombie playback + `Space` toggles invisible video!)*
  4. `VideoRemuxed` arriving after leaving `Viewer` must not spawn/play a background player. *(Violated at `state.rs:1056-1067`!)*
  5. `Failed` remux state is distinct from `Remuxed` and supports explicit retry. *(Violated — stringly-typed `video_remuxed_note`!)*

| Event / Trigger | From | Guard | To | Side Effects / Bug |
| --- | --- | --- | --- | --- |
| `ensure_video_player(V)` | no/other video | `video_path.is_some()` | playing `V` | creates `Player`, starts playing |
| `PlayerState::Failed(_)` | `Idle` | `remuxed_note.is_none()` | `Remuxing` | spawns `ffmpeg` writing `temp_dir/sony_db_viewer_preview_{stem}.mp4` (**collision!**) |
| `BgMessage::VideoRemuxed(A)` | `Remuxing(B)` | *(no check before line 1055!)* | `video_remuxing = false` | **BUG:** clears B's busy flag; next poll spawns duplicate `ffmpeg` |
| `BgMessage::VideoRemuxed(A, Ok)` | `nav != Viewer` | `video_asset_id == Some(A)` | creates `Player`, calls `play()` | **BUG:** starts invisible playback in Gallery/Overview |
| Leave `Viewer` / select still | playing `V` | — | player stays alive! | **BUG:** zombie 50 ms wakeups + `Space` toggles invisible video |

---

### 3.5 Drive Volume Scanner
- **Source:** `state.rs:225-226, 1050-1053, 1085-1104`
- **State variables:** `scanning_drives: bool`, `detected_cards: Vec<DetectedCard>`
- **States:** `Idle | Scanning`
- **Intended invariants:**
  1. Only the latest scan result (sync or async) may update `detected_cards` and `scanning_drives`. *(Violated — no `drive_scan_gen`!)*

| Event / Trigger | From | Guard | To | Side Effects / Bug |
| --- | --- | --- | --- | --- |
| `scan_detected_cards_async()` | `Idle` | `!scanning_drives` | `Scanning` | spawns thread |
| `scan_detected_cards_sync()` | `Scanning` | — | `Idle` | updates `detected_cards` *(bug: doesn't invalidate in-flight async)* |
| `BgMessage::DrivesScanned` | any | *(none!)* | `Idle` | **BUG:** stale async overwrites newer sync result |

---

### 3.6 Lightbox Zoom / Pan / Swipe Gesture Machine
- **Source:** `state.rs:248-252, 650-714`, `views/viewer.rs:264-350`
- **State variables:** `zoom`, `pan`, `lightbox_stage_size`, `lightbox_swipe_accum`, `lightbox_swipe_triggered`
- **States:** `Fit (zoom == 1.0, pan == (0,0)) | Zoomed (1.0 < zoom <= 6.0, clamped pan)`
- **Intended invariants:**
  1. `zoom == 1.0` ⇒ `pan == (0.0, 0.0)`.
  2. All values finite; `pan` clamped within bounds derived from `zoom` and `lightbox_stage_size`.
  3. Switching to a different photo (by ANY path: Prev/Next, Gallery click, DB jump, `select_by_stem`) resets view to `Fit` and resets swipe accumulators. *(Violated — only `step_selected_asset` called `lightbox_reset_view()`!)*
  4. A drag gesture started in `Fit` mode must not apply uninitialized `d.data_xy()` as a pan origin if `zoom` rises above `1.0` mid-drag. *(Violated in `views/viewer.rs:324-340`.)*

---

### 3.7 Gallery Density Pinch Machine
- **Source:** `state.rs:236-237, 716-733`, `views/gallery.rs:310-320`
- **State variables:** `gallery_cols: usize` (clamped `2..=6`), `gallery_pinch_accum: f32`
- **Intended invariants:**
  1. `2 <= gallery_cols <= 6`.
  2. `gallery_pinch_accum` resets on `GesturePhase::Began`, `GesturePhase::Ended`, `close_card()`, and `load_card_sync_or_async()`. *(Violated on close/reload at `state.rs:351-381, 1106-1145`.)*

---

### 3.8 Hex Inspector File & Offset Machine
- **Source:** `state.rs:270-274, 615-648`, `views/overview.rs:353-448`
- **State variables:** `hex_file_path`, `hex_file_label`, `hex_offset`, `hex_slice`, `hex_error`
- **States:** `Empty | Loaded(slice) | Error(msg)`
- **Intended invariants:**
  1. `Loaded` ⇒ `hex_file_path.is_some()` and `hex_error.is_none()`.
  2. When file is non-empty (`total_size > 0`), `hex_offset < total_size` so view never shows an empty dump silently. *(Violated when `open_hex_file` is called with `offset >= total_size`!)*
  3. `step_hex_offset` without an open file is a no-op.

---

### 3.9 Cross-Pane Selection & DB Jump State
- **Source:** `state.rs:230, 266-268, 518-537, 735-747, 991-999`, `views/db_inp.rs:182-191, 453-479`, `views/gallery.rs:226-236`, `views/db_m4root.rs:166-169`
- **State variables:** `selected_asset_idx`, `inp_type_filter`, `selected_inp_id`, `selected_prv_idx`
- **Intended invariants:**
  1. `selected_asset_idx` is always `None` when `card == None`, and `< card.assets.len()` when `Some`.
  2. Jumping to a specific INP record via `jump_to_inp_record(id)` (or detail link buttons) ensures the record is visible in the filtered list (clears conflicting `inp_type_filter`). *(Violated — `state.rs:991-994` and `views/db_inp.rs:458, 467, 476`.)*
  3. Selecting a different asset goes through one centralized transition resetting zoom/pan/swipe and stopping any video player. *(Violated across Gallery/M4ROOT/`select_by_stem`.)*

---

## 4. Confirmed Reachable Invalid States & Bugs (Prioritized)

### Issue 1 — **P0**: Unversioned Card Session Lifecycle, Split-Brain Load State, Cross-Card Cache Poisoning, & Hidden Error Banner
- **Status:** Open
- **Evidence:**
  1. `state.rs:351-407, 1006-1013`: No `card_gen` on `BgMessage::CardLoaded`; closing a card or opening Card B does not discard late `CardLoaded(A)`. Result: resurrects closed card, overwrites Card B, or clobbers B's loading flag and injects A's error banner.
  2. `state.rs:355-362, 596-613, 814-840, 1014-1049, 1115-1122`: No `card_gen` on `ThumbLoaded` / `PreviewLoaded`. Because Sony cards reuse IDs (`still-ISA07532`, `vid-C0001`), Card A's pixels/EXIF/histogram/errors silently poison Card B or populate caches when `card == None`.
  3. `state.rs:351-395, main.rs:73-74`: `load_card_sync_or_async` overwrites `card_path` and clears caches **without clearing `self.card`**. While Card B loads (or if opening B fails!), `self.card` still holds A, `self.card_path` points to B, and `poll()` spawns thumbnail workers for A.
  4. `views/home.rs:272-286` vs `views/mod.rs:216-221`: `error_banner` is only rendered in `Home` (and `Overview`), so failing to open a folder via toolbar "Open Card…" from `Gallery` / `Viewer` / DB views shows no error message.
  5. `state.rs:289, 343-347`: `AppState::new(Some(nonexistent))` leaves `card_path = Some(nonexistent)` with `card = None` and `error_banner = None`.
- **Planned fix:** Add `card_gen: u64` to `AppState` and session-scoped `BgMessage` variants; extract `clear_card_session_state()`; clear `card_path` on failure; run `load_card_sync_or_async(p, false)` for any `Some(p)` in `AppState::new`; render dismissible error banner in `views/mod.rs` for all non-Home views.

### Issue 2 — **P0/P1**: Video Player Zombie Playback, Stringly-Typed/Racy FFmpeg Remux State, & Cross-Card Temp Collision
- **Status:** Open
- **Evidence:**
  1. `state.rs:1054-1056`: `self.video_remuxing = false` executes *before* checking `self.video_asset_id == Some(asset_id)` and without any `card_gen` or `req_id`. A stale remux finishing for clip A clears B's busy flag, causing `poll_video_updates()` (`state.rs:979-986`) to spawn duplicate concurrent `ffmpeg` processes.
  2. `state.rs:888-909`: Remux temp path is `temp_dir/sony_db_viewer_preview_{stem}.mp4` (keyed only by stem `C0001`). Two cards both have `C0001.MP4`, so Card B plays Card A's cached video; interrupted/concurrent ffmpeg runs can read a partial file.
  3. `state.rs:853, 981`: Uses display text `video_remuxed_note.is_none()` as state-machine guard, conflating UI status text with control flow and blocking retry.
  4. `state.rs:735-747, 793-800, 842-880`, `main.rs:76-88, 122-129`, `views/mod.rs:152`, `views/viewer.rs:58`: Leaving `Viewer` or selecting a still photo leaves `video_player` alive and playing; `poll()` wakes every 50 ms forever, and `Space` in photo Lightbox toggles the invisible video.
  5. `state.rs:1056-1067`: `VideoRemuxed(Ok)` arriving while `nav != Viewer` creates a `Player` and calls `play()` in the background.
- **Planned fix:** Replace `(video_remuxing, video_remuxed_note)` with explicit `VideoRemuxState` enum (`Idle | Remuxing { req_id } | Remuxed { note } | Failed { error }`) + `video_remux_seq: u64`; add `stop_video_player()` and `set_nav()`; guard `VideoRemuxed` by `(card_gen, req_id, asset_id, nav == Viewer)`; hash canonical path + size + mtime for temp filename and write atomically via `.part` + rename; add `retry_video_remux()` + UI button; gate `Space` shortcut on active video asset.

### Issue 3 — **P1**: Out-of-Order Preview/Histogram Desync & Permanent Non-Retryable Decode Failures
- **Status:** Open
- **Evidence:**
  1. `state.rs:1034-1044`: Rapidly toggling `R`/`C`/`L`/`W` spawns concurrent decode threads for the same `asset_id` with different keys. Whichever finishes last blindly overwrites `self.histograms[asset_id]`, and switching back to a cached preview never updates the histogram.
  2. `state.rs:580, 804, 1025, 1046`, `views/viewer.rs:232-238`: Failed thumbnails (`failed_thumbs`) and previews (`preview_errors`) permanently block re-fetching until card close/reopen, with no Retry button.
- **Planned fix:** Store `CachedPreview { pixels, width, height, histogram }` per preview key; add `active_histogram(&asset_id)` falling back to thumbnail histogram; add `retry_selected_preview()` + "Retry Decode" button and `retry_failed_thumbs()`.

### Issue 4 — **P1/P2**: Unversioned Drive Scanner Race
- **Status:** Open
- **Evidence:**
  1. `state.rs:1050-1053, 1085-1104`: No generation counter on `BgMessage::DrivesScanned`. A stale async scan completing after `scan_detected_cards_sync()` (or after a newer async scan) overwrites `detected_cards` and clears `scanning_drives`.
- **Planned fix:** Add `drive_scan_gen: u64` to `AppState` and `BgMessage::DrivesScanned { scan_gen, cards }`, incrementing on every sync/async scan and dropping stale completions.

### Issue 5 — **P2**: Selection, Gesture, DB-Filter, & Hex Offset Hygiene
- **Status:** Open
- **Evidence:**
  1. `state.rs:523-537`, `views/gallery.rs:226-236`, `views/db_m4root.rs:166-169`: Only `step_selected_asset` resets Lightbox zoom/pan/swipe; selecting another asset from Gallery, M4ROOT, or `select_by_stem` leaks previous zoom/pan/swipe and video playback.
  2. `state.rs:351-381, 1106-1145`: `gallery_pinch_accum` is not reset on `close_card()` / `load_card_sync_or_async()`.
  3. `state.rs:991-994`, `views/db_inp.rs:458, 467, 476`: `jump_to_inp_record` does not clear a conflicting `inp_type_filter`, hiding the jumped-to record from the list.
  4. `state.rs:615-630`: `open_hex_file` accepts `offset >= total_size` without clamping.
  5. `views/viewer.rs:324-340`: Drag pan reads `d.data_xy()` on `Move`/`Up` without checking that `Down` started while `zoom > 1.0`.
- **Planned fix:** Centralize `select_asset_idx(idx)` calling `lightbox_reset_view()` and `stop_video_player()`; reset `gallery_pinch_accum` in `clear_card_session_state()`; clear conflicting `inp_type_filter` in `jump_to_inp_record` and route INP detail links through it; clamp `open_hex_file` offset inside file size; guard Lightbox drag pan with `lightbox_dragging_pan`.
