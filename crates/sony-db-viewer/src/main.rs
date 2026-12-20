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
        .map(PathBuf::from)
        .or_else(AppState::default_card_path);
    let mut s = AppState::new(initial);
    for a in args {
        if let Some(v) = a.strip_prefix("--view=") {
            s.nav = match v {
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
        }
    }
    if is_snap {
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
    s.request_missing_thumbs();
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
        Key::Left => s.step_selected_asset(-1),
        Key::Right => s.step_selected_asset(1),
        Key::Text(t) if t.eq_ignore_ascii_case("r") => {
            s.decode_mode = match s.decode_mode {
                DecodeMode::EmbeddedPreview => DecodeMode::Arw2Raw14Bit,
                DecodeMode::Arw2Raw14Bit => DecodeMode::EmbeddedPreview,
            };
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

    #[test]
    fn headless_runtime_renders_overview_and_switches_to_hex() {
        let state = AppState::new(AppState::default_card_path());
        let mut rt = Runtime::new(state, views::root_view, (1280.0, 820.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Card Overview"), "missing Card Overview in tree");
        assert!(a11y.contains("Hex Inspector"), "missing Hex Inspector in tree");

        let mut s2 = AppState::new(AppState::default_card_path());
        s2.nav = NavSection::HexViewer;
        let mut rt2 = Runtime::new(s2, views::root_view, (1280.0, 820.0), Env::new(true, 1.0));
        let _ = rt2.frame(0.016);
        let a11y2 = format!("{}", rt2.accessibility_json());
        assert!(a11y2.contains("Offset") || a11y2.contains("Hex"), "missing hex view");
    }

    #[test]
    fn gallery_filters_and_sorting_work_on_real_card() {
        let mut s = AppState::new(AppState::default_card_path());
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
        let mut s = AppState::new(AppState::default_card_path());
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
        let mut s = AppState::new(AppState::default_card_path());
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

        let mut sv = AppState::new(AppState::default_card_path());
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
            let mut s = AppState::new(AppState::default_card_path());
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
        let mut s = AppState::new(AppState::default_card_path());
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
        let path = AppState::default_card_path();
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
}
