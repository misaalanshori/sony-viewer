#![forbid(unsafe_code)]

mod state;
mod theme;
mod views;

use rune::{App, AppSpec, Key, KeyEvent, Tx, Waker};
use state::{AppState, DecodeMode, NavSection};
use std::path::PathBuf;
use std::time::Duration;

fn init() -> AppState {
    let args = rune::extra_args();
    let is_snap = args.iter().any(|a| a == "--snap")
        || std::env::args().any(|a| a == "--snap");
    let initial = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from);
    let mut s = AppState::new(initial);
    for a in args {
        if let Some(v) = a.strip_prefix("--view=") {
            s.nav = match v {
                "home" => NavSection::Home,
                "overview" => NavSection::Overview,
                "gallery" => NavSection::Gallery,
                "viewer" => NavSection::Viewer,
                "inp" => NavSection::DbInp,
                "prv" => NavSection::DbPrv,
                "int" => NavSection::DbInt,
                "m4root" => NavSection::DbM4Root,
                "avchd" => NavSection::DbAvchd,
                "hex" => NavSection::HexViewer,
                _ => s.nav,
            };
        } else if let Some(stem) = a.strip_prefix("--select=") {
            s.select_by_stem(stem);
        } else if a == "--raw" {
            s.decode_mode = DecodeMode::Arw2Raw14Bit;
        } else if a == "--no-color-profile" {
            s.raw_opts.apply_sony_color_profile = false;
        } else if a == "--no-lens-profile" {
            s.raw_opts.apply_lens_profile = false;
        }
    }
    if is_snap {
        if s.nav == NavSection::Home {
            s.scan_detected_cards_sync();
        }
        s.preload_thumbs_sync(12);
        if s.nav == NavSection::Viewer {
            s.preload_selected_preview_sync();
            if let Some(asset) = s.selected_asset().cloned()
                && matches!(asset.kind, sony_card::MediaKind::VideoMp4 | sony_card::MediaKind::VideoMts)
            {
                s.ensure_video_player(&asset);
            }
        }
    }
    s
}

fn setup(s: &mut AppState, waker: Waker) {
    s.waker = Some(waker);
    s.scan_detected_cards_async();
    if s.card.is_some() {
        s.request_missing_thumbs();
    }
}

fn poll(s: &mut AppState, _dt: f64, tx: &mut Tx) -> bool {
    let mut changed = s.drain_bg();
    if s.card.is_some() {
        s.request_missing_thumbs();
    }
    if s.nav == NavSection::Viewer {
        s.ensure_selected_preview();
        if s.poll_video_updates() {
            changed = true;
        }
    }
    if s.loading_card
        || s.scanning_drives
        || !s.pending_thumbs.is_empty()
        || !s.pending_previews.is_empty()
        || s.video_remuxing
        || s.video_player.as_ref().is_some_and(|p| p.is_playing())
    {
        tx.wake_after(Duration::from_millis(50));
    }
    changed
}

fn on_key(s: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if s.nav != NavSection::Viewer {
        return false;
    }
    match &event.key {
        Key::Escape if s.zoom > 1.0 => s.lightbox_reset_view(),
        Key::Left => s.step_selected_asset(-1),
        Key::Right => s.step_selected_asset(1),
        Key::Text(t) if t.eq_ignore_ascii_case("r") => {
            s.decode_mode = match s.decode_mode {
                DecodeMode::EmbeddedPreview => DecodeMode::Arw2Raw14Bit,
                DecodeMode::Arw2Raw14Bit => DecodeMode::EmbeddedPreview,
            };
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("c") && s.decode_mode == DecodeMode::Arw2Raw14Bit => {
            s.raw_opts.apply_sony_color_profile = !s.raw_opts.apply_sony_color_profile;
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("l") && s.decode_mode == DecodeMode::Arw2Raw14Bit => {
            s.raw_opts.apply_lens_profile = !s.raw_opts.apply_lens_profile;
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("w") && s.decode_mode == DecodeMode::Arw2Raw14Bit => {
            s.raw_opts.wb_preset = s.raw_opts.wb_preset.next();
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("f") => s.show_faces = !s.show_faces,
        Key::Text(t) if t == " " => {
            if let Some(p) = &s.video_player {
                if p.is_playing() {
                    p.pause();
                } else {
                    p.play();
                }
            }
        }
        _ => return false,
    }
    true
}

fn main() {
    let spec = AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Sony Image DB Viewer", (1360.0, 860.0), init, views::root_view)
    };
    App::new(spec).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::MediaFilter;
    use rune::{Env, Runtime};

    fn sample_card_path() -> Option<PathBuf> {
        let d = std::path::Path::new(r"D:\");
        if d.join("AVF_INFO").exists() || d.join("DCIM").exists() {
            Some(d.to_path_buf())
        } else {
            None
        }
    }

    #[test]
    fn headless_runtime_renders_overview_and_switches_to_hex() {
        let state = AppState::new(sample_card_path());
        let mut rt = Runtime::new(state, views::root_view, (1280.0, 820.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Card Overview"), "missing Card Overview in tree");
        assert!(a11y.contains("Hex Inspector"), "missing Hex Inspector in tree");

        let mut s2 = AppState::new(sample_card_path());
        s2.nav = NavSection::HexViewer;
        let mut rt2 = Runtime::new(s2, views::root_view, (1280.0, 820.0), Env::new(true, 1.0));
        let _ = rt2.frame(0.016);
        let a11y2 = format!("{}", rt2.accessibility_json());
        assert!(a11y2.contains("Offset") || a11y2.contains("Hex"), "missing hex view");
    }

    #[test]
    fn gallery_filters_and_sorting_work_on_real_card() {
        let mut s = AppState::new(sample_card_path());
        if s.card.is_none() {
            return;
        }
        assert_eq!(s.filtered_asset_indices().len(), 170);

        s.media_filter = MediaFilter::Video;
        assert_eq!(s.filtered_asset_indices().len(), 1);

        s.media_filter = MediaFilter::HasFaces;
        assert_eq!(s.filtered_asset_indices().len(), 33);

        s.media_filter = MediaFilter::DeletedJpg;
        assert_eq!(s.filtered_asset_indices().len(), 169);

        s.media_filter = MediaFilter::All;
        s.search = rune::TextEdit::new("ISA07533");
        assert_eq!(s.filtered_asset_indices().len(), 1);

        s.search = rune::TextEdit::new("");
        assert!(s.select_by_stem("ISA07533"));
        assert_eq!(s.selected_asset().unwrap().stem, "ISA07533");
    }

    #[test]
    fn headless_gallery_renders_thumbs_and_inspector() {
        let mut s = AppState::new(sample_card_path());
        s.nav = NavSection::Gallery;
        s.preload_thumbs_sync(4);
        let mut rt = Runtime::new(s, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("ISA07532"), "missing ISA07532 in gallery");
        assert!(a11y.contains("RGB Histogram"), "missing RGB Histogram in inspector");
    }

    #[test]
    fn face_box_orientation_transform_matches_exif() {
        // Landscape sensor 6000x4000, box at (1000, 500) size (600, 400)
        let b1 = state::transform_face_box(1000, 500, 600, 400, 6000.0, 4000.0, 1, "F1".into());
        assert!((b1.x - 1000.0 / 6000.0).abs() < 1e-4);
        assert!((b1.y - 500.0 / 4000.0).abs() < 1e-4);
        assert!((b1.w - 600.0 / 6000.0).abs() < 1e-4);
        assert!((b1.h - 400.0 / 4000.0).abs() < 1e-4);

        // Orientation 8 (270° CW): swaps x/y axes and flips y
        let b8 = state::transform_face_box(1000, 500, 600, 400, 6000.0, 4000.0, 8, "F1".into());
        assert!((b8.x - 500.0 / 4000.0).abs() < 1e-4);
        assert!((b8.y - (6000.0 - 1600.0) / 6000.0).abs() < 1e-4);
        assert!((b8.w - 400.0 / 4000.0).abs() < 1e-4);
        assert!((b8.h - 600.0 / 6000.0).abs() < 1e-4);
    }

    #[test]
    fn headless_lightbox_and_video_views_render() {
        let mut s = AppState::new(sample_card_path());
        if s.card.is_none() {
            return;
        }
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        s.preload_selected_preview_sync();
        let mut rt = Runtime::new(s, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("ISA07533"), "missing ISA07533 in lightbox");
        assert!(a11y.contains("Faces"), "missing Faces toggle");

        let mut sv = AppState::new(sample_card_path());
        assert!(sv.select_by_stem("C0001"));
        sv.nav = NavSection::Viewer;
        if let Some(asset) = sv.selected_asset().cloned() {
            sv.ensure_video_player(&asset);
        }
        let mut rtv = Runtime::new(sv, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
        let _ = rtv.frame(0.016);
        let a11yv = format!("{}", rtv.accessibility_json());
        assert!(a11yv.contains("C0001"), "missing C0001 in video player");
        assert!(a11yv.contains("Face Timeline"), "missing Face Timeline");
    }

    #[test]
    fn every_nav_section_renders_cleanly_on_real_card() {
        let sections = [
            (NavSection::Home, "Open Sony Card Folder"),
            (NavSection::Overview, "Database Integrity Audit"),
            (NavSection::Gallery, "ISA07532"),
            (NavSection::Viewer, "Faces"),
            (NavSection::DbInp, "Active Record Browser"),
            (NavSection::DbPrv, "Playback Quick-Index Header"),
            (NavSection::DbInt, "Thumbnail Pool"),
            (NavSection::DbM4Root, "MEDIAPRO.XML"),
            (NavSection::DbAvchd, "DSLR-00002G_MC1"),
            (NavSection::HexViewer, "Offset"),
        ];
        for (nav, expected) in sections {
            let mut s = AppState::new(sample_card_path());
            if s.card.is_none() {
                return;
            }
            s.nav = nav;
            if nav == NavSection::Gallery {
                s.preload_thumbs_sync(2);
            }
            let mut rt = Runtime::new(s, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
            let _ = rt.frame(0.016);
            let a11y = format!("{}", rt.accessibility_json());
            assert!(
                a11y.contains(expected),
                "section {nav:?} missing expected text {expected:?}"
            );
        }
    }

    #[test]
    fn theme_toggle_and_hex_paging_work() {
        let mut s = AppState::new(sample_card_path());
        assert!(s.dark);
        s.dark = false;
        assert!(!s.dark);
        if s.card.is_some() {
            s.step_hex_offset(512);
            assert_eq!(s.hex_offset, 512);
            s.step_hex_offset(-512);
            assert_eq!(s.hex_offset, 0);
        }
    }

    #[test]
    fn gallery_and_other_panes_scroll_with_mouse_wheel() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let assert_scrolls = |rt: &mut Runtime<AppState>, key: &str, min_max: f64, dy: f32| {
            rt.frame(0.0);
            rt.frame(1.0 / 60.0);
            let max_y = rt.scroll_max_f64(key).map(|(_, m)| m).unwrap_or(0.0);
            assert!(
                max_y > min_max,
                "expected {key} scroll_max > {min_max}, got {max_y}"
            );
            let info = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing element {key}"));
            let cx = info.rect[0] + info.rect[2] * 0.5;
            let cy = info.rect[1] + info.rect[3] * 0.5;
            rt.wheel(cx, cy, dy);
            for _ in 0..10 {
                rt.frame(1.0 / 60.0);
            }
            let off_y = rt.scroll_offset_f64(key).map(|(_, o)| o).unwrap_or(0.0);
            assert!(
                off_y > 10.0,
                "expected {key} to scroll after wheel({dy}) at ({cx},{cy}), got offset {off_y} (max {max_y})"
            );
        };

        let mut s_gallery = AppState::new(path.clone());
        s_gallery.nav = NavSection::Gallery;
        s_gallery.preload_thumbs_sync(4);
        let mut rt_gallery =
            Runtime::new(s_gallery, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        assert_scrolls(&mut rt_gallery, "gallery-scroll", 500.0, -240.0);
        assert_scrolls(&mut rt_gallery, "inspector-scroll", 0.0, -120.0);

        let mut s_overview = AppState::new(path.clone());
        s_overview.nav = NavSection::Overview;
        let mut rt_overview =
            Runtime::new(s_overview, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        assert_scrolls(&mut rt_overview, "overview-scroll", 0.0, -120.0);

        let mut s_inp = AppState::new(path);
        s_inp.nav = NavSection::DbInp;
        let mut rt_inp = Runtime::new(s_inp, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        assert_scrolls(&mut rt_inp, "db-inp-scroll", 0.0, -120.0);
        assert_scrolls(&mut rt_inp, "db-inp-list-scroll", 0.0, -120.0);
    }

    #[test]
    fn default_startup_opens_main_menu_without_hardcoded_card() {
        let s = AppState::new(None);
        assert_eq!(s.nav, NavSection::Home);
        assert!(s.card.is_none());
        assert!(s.card_path.is_none());

        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Open Sony Card Folder"), "missing open button");
        assert!(a11y.contains("Detected Sony Cards"), "missing detected section");
        assert!(a11y.contains("Recent Folders"), "missing recent section");
        assert!(a11y.contains("Sony Alpha"), "missing Sony Alpha hero text");
    }

    #[test]
    fn recent_cards_persistence_round_trips_and_deduplicates() {
        let tmp = std::env::temp_dir().join(format!(
            "sony_db_viewer_recent_test_{}.txt",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);
        assert!(state::load_recent_cards_from(&tmp).is_empty());

        let mut list = Vec::new();
        for i in 0..10 {
            state::record_recent_card_to(
                Some(&tmp),
                &mut list,
                PathBuf::from(format!(r"C:\Cards\Card{i}")),
            );
        }
        assert_eq!(list.len(), state::MAX_RECENT_CARDS);
        assert_eq!(list[0], PathBuf::from(r"C:\Cards\Card9"));

        // Re-record an existing entry -> moves to front, no duplicate.
        state::record_recent_card_to(
            Some(&tmp),
            &mut list,
            PathBuf::from(r"C:\Cards\Card5"),
        );
        assert_eq!(list.len(), state::MAX_RECENT_CARDS);
        assert_eq!(list[0], PathBuf::from(r"C:\Cards\Card5"));

        let reloaded = state::load_recent_cards_from(&tmp);
        assert_eq!(reloaded, list);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn close_card_clears_state_and_returns_to_main_menu() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        assert!(s.card.is_some());
        assert_ne!(s.nav, NavSection::Home);

        s.close_card();
        assert!(s.card.is_none());
        assert!(s.card_path.is_none());
        assert!(s.selected_asset_idx.is_none());
        assert_eq!(s.nav, NavSection::Home);
    }

    #[test]
    fn main_menu_scrolls_on_short_window() {
        let s = AppState::new(None);
        let mut rt = Runtime::new(s, views::root_view, (1100.0, 520.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let max_y = rt.scroll_max_f64("home-scroll").map(|(_, m)| m).unwrap_or(0.0);
        assert!(max_y > 0.0, "expected home-scroll to overflow at 520px height, got {max_y}");
        let info = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("home-scroll"))
            .expect("missing home-scroll");
        let cx = info.rect[0] + info.rect[2] * 0.5;
        let cy = info.rect[1] + info.rect[3] * 0.5;
        rt.wheel(cx, cy, -180.0);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let off_y = rt.scroll_offset_f64("home-scroll").map(|(_, o)| o).unwrap_or(0.0);
        assert!(off_y > 10.0, "expected home-scroll to move, got {off_y}");
    }

    #[test]
    fn lightbox_pinch_ctrl_wheel_and_two_finger_pan_work() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        s.preload_selected_preview_sync();
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        // Touchpad / touchscreen pinch anchored right-of-center & above-center
        rt.magnify_event(
            rune::MagnifyEvent::new(0.5)
                .at(cx + 80.0, cy - 40.0)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.zoom > 1.4,
            "expected zoom > 1.4 after pinch, got {}",
            rt.state.zoom
        );
        assert!(
            rt.state.pan.0 < 0.0,
            "expected pan.0 < 0 to anchor right-of-center pinch, got {:?}",
            rt.state.pan
        );

        let pan_before = rt.state.pan;
        rt.wheel_event(
            rune::WheelEvent::new(40.0, -30.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert!(
            (rt.state.pan.0 - (pan_before.0 + 40.0)).abs() < 0.5
                && (rt.state.pan.1 - (pan_before.1 - 30.0)).abs() < 0.5,
            "expected two-finger pan delta (40, -30), before={pan_before:?}, after={:?}",
            rt.state.pan
        );

        // Ctrl+wheel zooms back out
        let zoom_before = rt.state.zoom;
        rt.magnify_event(rune::MagnifyEvent::new(-0.6).at(cx, cy).wheel(true));
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.zoom < zoom_before,
            "expected Ctrl+wheel to zoom out from {zoom_before}, got {}",
            rt.state.zoom
        );
    }

    #[test]
    fn lightbox_swipe_navigates_at_fit_and_ignores_momentum() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        assert!(s.select_by_stem("ISA07533"));
        let start_idx = s.selected_asset_idx.unwrap();
        s.nav = NavSection::Viewer;
        s.preload_selected_preview_sync();
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        // 2-finger touchpad swipe left
        rt.wheel_event(
            rune::WheelEvent::new(-45.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Began),
        );
        rt.wheel_event(
            rune::WheelEvent::new(-45.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx,
            Some(start_idx + 1),
            "expected swipe left to advance asset"
        );

        // Trailing momentum event must not double-skip
        rt.wheel_event(
            rune::WheelEvent::new(-120.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .momentum(true)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx,
            Some(start_idx + 1),
            "momentum must not double-skip"
        );

        rt.wheel_event(
            rune::WheelEvent::new(0.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(1.0 / 60.0);

        // 1-finger touchscreen swipe right -> back to start_idx
        rt.touch(1, rune::TouchPhase::Started, cx - 80.0, cy, 0.0);
        rt.touch(1, rune::TouchPhase::Moved, cx + 60.0, cy, 0.02);
        rt.touch(1, rune::TouchPhase::Ended, cx + 60.0, cy, 0.04);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx,
            Some(start_idx),
            "expected touch swipe right to go back"
        );
    }

    #[test]
    fn lightbox_touch_pinch_zooms_image() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        s.preload_selected_preview_sync();
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        rt.touch(1, rune::TouchPhase::Started, cx - 40.0, cy, 0.0);
        rt.touch(2, rune::TouchPhase::Started, cx + 40.0, cy, 0.01);
        rt.touch(1, rune::TouchPhase::Moved, cx - 90.0, cy, 0.02);
        rt.touch(2, rune::TouchPhase::Moved, cx + 90.0, cy, 0.03);
        rt.touch(1, rune::TouchPhase::Ended, cx - 90.0, cy, 0.04);
        rt.touch(2, rune::TouchPhase::Ended, cx + 90.0, cy, 0.05);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rt.state.zoom > 1.2,
            "expected touch pinch to zoom image above 1.2, got {}",
            rt.state.zoom
        );
    }

    #[test]
    fn gallery_pinch_adjusts_column_density_within_bounds() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        s.nav = NavSection::Gallery;
        assert_eq!(s.gallery_cols, 4);
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let vp = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("gallery-scroll"))
            .expect("missing gallery-scroll");
        let cx = vp.rect[0] + vp.rect[2] * 0.5;
        let cy = vp.rect[1] + vp.rect[3] * 0.5;

        // Pinch out -> bigger cards -> fewer columns (4 -> 3)
        rt.magnify_event(
            rune::MagnifyEvent::new(0.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Began),
        );
        rt.magnify_event(
            rune::MagnifyEvent::new(0.3)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.magnify_event(
            rune::MagnifyEvent::new(0.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 3);

        // Pinch in twice -> smaller cards -> more columns (3 -> 5)
        rt.magnify_event(
            rune::MagnifyEvent::new(-0.5)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.magnify_event(
            rune::MagnifyEvent::new(0.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 5);

        // Extreme pinches clamp cleanly to 2..=6
        rt.magnify_event(
            rune::MagnifyEvent::new(-2.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 6);

        rt.magnify_event(
            rune::MagnifyEvent::new(3.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 2);
    }

    #[test]
    fn touch_edge_swipes_reveal_closed_sidebar_and_inspector() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        s.nav = NavSection::Gallery;
        s.sidebar.set_open(false);
        s.inspector.set_open(false);
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.sidebar.is_open());
        assert!(!rt.state.inspector.is_open());

        // Left edge swipe inward reveals Sidebar
        rt.touch(1, rune::TouchPhase::Started, 6.0, 400.0, 0.0);
        rt.touch(1, rune::TouchPhase::Moved, 90.0, 400.0, 0.02);
        rt.touch(1, rune::TouchPhase::Ended, 90.0, 400.0, 0.04);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.sidebar.is_open(), "expected left edge swipe to open sidebar");

        // Right edge swipe inward reveals Inspector
        rt.touch(2, rune::TouchPhase::Started, 1354.0, 400.0, 0.10);
        rt.touch(2, rune::TouchPhase::Moved, 1260.0, 400.0, 0.12);
        rt.touch(2, rune::TouchPhase::Ended, 1260.0, 400.0, 0.14);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.inspector.is_open(),
            "expected right edge swipe to open inspector"
        );
    }

    #[test]
    fn lightbox_drag_pan_tracks_pointer_one_to_one_across_multiple_moves() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        s.preload_selected_preview_sync();
        s.lightbox_zoom_by(2.5, None);
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        // Multi-step mouse/touchpad drag: 10 steps of (+5, -3) = total (+50, -30)
        rt.pointer_down(cx, cy);
        for i in 1..=10 {
            rt.pointer_move(cx + 5.0 * i as f32, cy - 3.0 * i as f32);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(cx + 50.0, cy - 30.0);
        rt.frame(1.0 / 60.0);
        assert!(
            (rt.state.pan.0 - 50.0).abs() < 1.5 && (rt.state.pan.1 - (-30.0)).abs() < 1.5,
            "expected 1:1 mouse/touchpad drag pan (+50, -30), got {:?}",
            rt.state.pan
        );

        // Multi-step 1-finger touch pan while zoomed: 10 steps of (-4, +2) = total (-40, +20)
        let pan_before = rt.state.pan;
        rt.touch(1, rune::TouchPhase::Started, cx, cy, 0.0);
        for i in 1..=10 {
            rt.touch(
                1,
                rune::TouchPhase::Moved,
                cx - 4.0 * i as f32,
                cy + 2.0 * i as f32,
                0.01 * i as f64,
            );
            rt.frame(1.0 / 60.0);
        }
        rt.touch(1, rune::TouchPhase::Ended, cx - 40.0, cy + 20.0, 0.11);
        rt.frame(1.0 / 60.0);
        assert!(
            (rt.state.pan.0 - (pan_before.0 - 40.0)).abs() < 1.5
                && (rt.state.pan.1 - (pan_before.1 + 20.0)).abs() < 1.5,
            "expected 1:1 touch drag pan delta (-40, +20) from {pan_before:?}, got {:?}",
            rt.state.pan
        );

        // Small touch wiggle at Fit zoom (total +20 pt < 55 pt threshold) must NOT swipe
        rt.state.lightbox_reset_view();
        rt.frame(1.0 / 60.0);
        let idx_before = rt.state.selected_asset_idx;
        rt.touch(2, rune::TouchPhase::Started, cx, cy, 0.2);
        for i in 1..=10 {
            rt.touch(
                2,
                rune::TouchPhase::Moved,
                cx + 2.0 * i as f32,
                cy,
                0.2 + 0.01 * i as f64,
            );
            rt.frame(1.0 / 60.0);
        }
        rt.touch(2, rune::TouchPhase::Ended, cx + 20.0, cy, 0.31);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx, idx_before,
            "small 20pt multi-step touch drag must not falsely trigger swipe navigation"
        );
    }

    #[test]
    fn raw_profile_toggles_render_and_update_preview_cache_key() {
        let path = sample_card_path();
        if path.is_none() {
            return;
        }
        let mut s = AppState::new(path);
        assert!(s.select_by_stem("ISA07532"));
        s.nav = NavSection::Viewer;
        s.decode_mode = DecodeMode::Arw2Raw14Bit;

        let k_default = s.preview_cache_key("ISA07532");
        s.raw_opts.apply_sony_color_profile = false;
        let k_no_color = s.preview_cache_key("ISA07532");
        s.raw_opts.apply_sony_color_profile = true;
        s.raw_opts.apply_lens_profile = false;
        let k_no_lens = s.preview_cache_key("ISA07532");
        s.raw_opts.apply_lens_profile = true;
        s.raw_opts.wb_preset = sony_card::WbPresetChoice::Tungsten;
        let k_tungsten = s.preview_cache_key("ISA07532");

        assert_ne!(k_default, k_no_color);
        assert_ne!(k_default, k_no_lens);
        assert_ne!(k_default, k_tungsten);

        s.raw_opts = sony_card::RawDevelopOptions::default();
        s.preload_selected_preview_sync();
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Color: Sony"), "missing Color: Sony toggle");
        assert!(a11y.contains("Lens: ON"), "missing Lens: ON toggle");
        assert!(a11y.contains("WB: As-Shot"), "missing WB: As-Shot toggle");
        assert!(
            a11y.contains("Sony SR2 & Lens Profile"),
            "missing Sony SR2 & Lens Profile inspector section"
        );
    }
}
