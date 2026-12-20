use rune::{Color, hex};
use rune_kit::{Kit, PaletteSeed};

/// Sony Alpha inspired theme (`#f06a22` Alpha orange accent).
pub fn sony_kit(dark: bool) -> Kit {
    let seed = if dark {
        PaletteSeed {
            bg: hex("#111316").unwrap_or(Color::BLACK),
            fg: hex("#e8ecf0").unwrap_or(Color::WHITE),
            accent: hex("#f06a22").unwrap_or(Color::WHITE),
        }
    } else {
        PaletteSeed {
            bg: hex("#f4f5f7").unwrap_or(Color::WHITE),
            fg: hex("#181b20").unwrap_or(Color::BLACK),
            accent: hex("#d95712").unwrap_or(Color::BLACK),
        }
    };
    Kit::from_palette(seed)
}

pub fn accent_orange(dark: bool) -> Color {
    if dark {
        hex("#f06a22").unwrap_or(Color::WHITE)
    } else {
        hex("#d95712").unwrap_or(Color::BLACK)
    }
}

pub fn status_ok(dark: bool) -> Color {
    if dark {
        hex("#34c77b").unwrap_or(Color::WHITE)
    } else {
        hex("#15803d").unwrap_or(Color::BLACK)
    }
}

pub fn status_warn(dark: bool) -> Color {
    if dark {
        hex("#f59e0b").unwrap_or(Color::WHITE)
    } else {
        hex("#b45309").unwrap_or(Color::BLACK)
    }
}

pub fn status_err(dark: bool) -> Color {
    if dark {
        hex("#f87171").unwrap_or(Color::WHITE)
    } else {
        hex("#b91c1c").unwrap_or(Color::BLACK)
    }
}

pub fn status_info(dark: bool) -> Color {
    if dark {
        hex("#60a5fa").unwrap_or(Color::WHITE)
    } else {
        hex("#1d4ed8").unwrap_or(Color::BLACK)
    }
}

pub fn card_surface(dark: bool) -> Color {
    if dark {
        hex("#191c22").unwrap_or(Color::BLACK)
    } else {
        hex("#ffffff").unwrap_or(Color::WHITE)
    }
}

pub fn card_border(dark: bool) -> Color {
    if dark {
        hex("#2a2f3a").unwrap_or(Color::BLACK)
    } else {
        hex("#dde1e8").unwrap_or(Color::BLACK)
    }
}

pub fn subtle_surface(dark: bool) -> Color {
    if dark {
        hex("#20242c").unwrap_or(Color::BLACK)
    } else {
        hex("#ebeef3").unwrap_or(Color::WHITE)
    }
}
