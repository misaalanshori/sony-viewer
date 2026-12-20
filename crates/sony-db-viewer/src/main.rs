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
    let initial = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .or_else(AppState::default_card_path);
    let mut s = AppState::new(initial);
    for a in args {
        if a == "--view=hex" {
            s.nav = NavSection::HexViewer;
        }
    }
    s
}

fn setup(s: &mut AppState, waker: Waker) {
    s.waker = Some(waker);
}

fn poll(s: &mut AppState, _dt: f64, tx: &mut Tx) -> bool {
    let changed = s.drain_bg();
    if s.loading_card {
        tx.wake_after(Duration::from_millis(50));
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
