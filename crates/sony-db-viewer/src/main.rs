#![forbid(unsafe_code)]

mod state;
mod theme;
mod views;

use rune::{App, AppSpec, Tx, Waker};
use state::{AppState, NavSection};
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
        }
    }
    if is_snap {
        s.preload_thumbs_sync(12);
    }
    s
}

fn setup(s: &mut AppState, waker: Waker) {
    s.waker = Some(waker);
    s.request_missing_thumbs();
}

fn poll(s: &mut AppState, _dt: f64, tx: &mut Tx) -> bool {
    let changed = s.drain_bg();
    if s.card.is_some() {
        s.request_missing_thumbs();
    }
    if s.loading_card || !s.pending_thumbs.is_empty() {
        tx.wake_after(Duration::from_millis(60));
    }
    changed
}

fn main() {
    let spec = AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("Sony Image DB Viewer", (1280.0, 820.0), init, views::root_view)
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
}
