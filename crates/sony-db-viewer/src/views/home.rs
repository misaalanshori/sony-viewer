use rune::{Color, El, ScrollSpec, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::format_bytes;

use crate::state::{AppState, NavSection};
use crate::theme;

fn open_folder_dialog(_s: &mut AppState, tx: &mut rune::Tx) {
    let opts = rune::FileDialogOptions {
        title: "Select Sony Memory Card Root Folder".into(),
        ..Default::default()
    };
    tx.open_folder(opts, |st: &mut AppState, res, _| {
        if let Ok(Some(folder)) = res {
            st.load_card_sync_or_async(folder, true);
        }
    });
}

fn badge(txt: impl Into<String>, fg: Color, bg: Color, k: &Kit) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(4.0)
        .fill(bg)
        .child(text(txt.into()).font(k.ty.small_medium).color(fg))
}

fn cap_card(title: &str, tag: &str, desc: &str, s: &AppState, k: &Kit) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .px(12.0)
        .py(11.0)
        .gap(5.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(6.0)
                .child(
                    text(title)
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong)
                        .truncate(),
                )
                .child(badge(
                    tag,
                    theme::accent_orange(s.dark),
                    theme::subtle_surface(s.dark),
                    k,
                )),
        )
        .child(text(desc).font(k.ty.small).color(k.c.text_weak).wrap())
}

pub fn view_home(s: &AppState, k: &Kit) -> El {
    let accent = theme::accent_orange(s.dark);
    let card_bg = theme::card_surface(s.dark);
    let border = theme::card_border(s.dark);
    let subtle = theme::subtle_surface(s.dark);
    let ok = theme::status_ok(s.dark);
    let info = theme::status_info(s.dark);
    let warn = theme::status_warn(s.dark);

    let mut inner = col()
        .w_full()
        .max_w(980.0)
        .gap(16.0)
        .px(24.0)
        .py(22.0);

    // Standalone header bar when no card is loaded (SplitView toolbar is hidden).
    if s.card.is_none() {
        inner = inner.child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(12.0)
                .child(
                    row()
                        .items_center()
                        .gap(10.0)
                        .child(
                            el().px(8.0)
                                .py(4.0)
                                .radius(6.0)
                                .fill(accent)
                                .child(
                                    text("α")
                                        .font(k.ty.body_medium)
                                        .color(Color::WHITE),
                                ),
                        )
                        .child(
                            col()
                                .gap(1.0)
                                .child(
                                    text("Sony Image DB Viewer")
                                        .font(k.ty.body_medium)
                                        .color(k.c.text_strong),
                                )
                                .child(
                                    text("Sony Alpha Card & Binary Database Inspector")
                                        .font(k.ty.small)
                                        .color(k.c.text_weak),
                                ),
                        ),
                )
                .child(
                    row()
                        .items_center()
                        .gap(8.0)
                        .child(badge("Read-only · Zero writes to card", ok, subtle, k))
                        .child(
                            Button::new(if s.dark { "Light" } else { "Dark" })
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Small)
                                .on_press(|st: &mut AppState| st.dark = !st.dark)
                                .build(k)
                                .key("home-btn-theme"),
                        ),
                ),
        );
    }

    // Active card strip when returning to Main Menu with a card already loaded.
    if let Some(card) = &s.card {
        let total_bytes: u64 = card.files.iter().map(|f| f.size).sum();
        inner = inner.child(
            row()
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .items_center()
                .radius(8.0)
                .fill(card_bg)
                .border(1.0, accent)
                .child(badge("ACTIVE CARD", accent, subtle, k))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(card.root.display().to_string())
                                .font(k.ty.small_medium)
                                .color(k.c.text_strong)
                                .truncate(),
                        )
                        .child(
                            text(format!(
                                "{} assets ({} stills, {} video) · {} files · {}",
                                card.integrity.total_assets,
                                card.integrity.still_count,
                                card.integrity.video_count,
                                card.files.len(),
                                format_bytes(total_bytes)
                            ))
                            .font(k.ty.small)
                            .color(k.c.text_weak)
                            .truncate(),
                        ),
                )
                .child(
                    Button::new("Resume Card")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| {
                            if st.card.as_ref().is_some_and(|c| !c.assets.is_empty()) {
                                st.set_nav(NavSection::Gallery);
                            } else {
                                st.set_nav(NavSection::Overview);
                            }
                        })
                        .build(k)
                        .key("btn-resume-card"),
                )
                .child(
                    Button::new("Close Card")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| st.close_card())
                        .build(k)
                        .key("btn-home-close-card"),
                ),
        );
    }

    // Hero card with primary Open button and drag-and-drop dropzone strip.
    let mut hero = col()
        .w_full()
        .px(22.0)
        .py(20.0)
        .gap(12.0)
        .radius(12.0)
        .fill(card_bg)
        .border(1.0, border)
        .child(
            text("Sony Alpha Memory Card & Database Inspector")
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(
            text("Inspect every database file (AVF_INFO, M4ROOT, AVCHD), decode 14-bit ARW2 RAWs with Sony MakerNote EXIF, view 0x0032 face detection boxes, and play XAVC S video with live KLV rtmd telemetry — strictly read-only.")
                .font(k.ty.small)
                .color(k.c.text_weak)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    Button::new("Open Sony Card Folder…")
                        .variant(ButtonVariant::Contrast)
                        .on_press(open_folder_dialog)
                        .build(k)
                        .key("home-btn-open-folder"),
                )
                .child(
                    Button::new(if s.scanning_drives {
                        "Scanning…"
                    } else {
                        "Rescan Drives"
                    })
                    .variant(ButtonVariant::Ghost)
                    .on_press(|st: &mut AppState| st.scan_detected_cards_async())
                    .build(k)
                    .key("home-btn-rescan"),
                ),
        )
        .child(
            row()
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(8.0)
                .items_center()
                .radius(7.0)
                .fill(subtle)
                .border(1.0, border)
                .child(badge("DROPZONE", info, card_bg, k))
                .child(
                    text("Drag & drop a Sony memory card root folder (or any file inside it) anywhere onto this window to open it.")
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .wrap(),
                ),
        );

    if s.loading_card {
        hero = hero.child(
            row()
                .gap(8.0)
                .items_center()
                .child(badge("LOADING", accent, subtle, k))
                .child(
                    text(&s.status_line)
                        .font(k.ty.small)
                        .color(k.c.text_strong),
                ),
        );
    }

    if let Some(err) = &s.error_banner {
        hero = hero.child(
            row()
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .items_center()
                .radius(6.0)
                .fill(subtle)
                .border(1.0, warn)
                .child(badge("ERROR", warn, card_bg, k))
                .child(text(err).font(k.ty.small).color(k.c.text_strong).wrap()),
        );
    }

    inner = inner.child(hero);

    // Two-column deck: Detected Sony Cards + Recent Folders.
    let mut detected_col = col()
        .grow(1.0)
        .min_w(0.0)
        .px(14.0)
        .py(14.0)
        .gap(10.0)
        .radius(10.0)
        .fill(card_bg)
        .border(1.0, border)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text("Detected Sony Cards")
                        .font(k.ty.body_medium)
                        .color(k.c.text_strong),
                )
                .child(badge(
                    if s.scanning_drives {
                        "Scanning…".to_string()
                    } else {
                        format!("{} found", s.detected_cards.len())
                    },
                    if s.detected_cards.is_empty() {
                        k.c.text_weak
                    } else {
                        ok
                    },
                    subtle,
                    k,
                )),
        );

    if s.detected_cards.is_empty() {
        detected_col = detected_col.child(
            col()
                .w_full()
                .px(12.0)
                .py(16.0)
                .gap(4.0)
                .radius(7.0)
                .fill(subtle)
                .child(
                    text(if s.scanning_drives {
                        "Scanning mounted drives for AVF_INFO, M4ROOT, AVCHD, or DCIM/*MSDCF…"
                    } else {
                        "No Sony camera memory cards detected on mounted drives."
                    })
                    .font(k.ty.small)
                    .color(k.c.text_weak)
                    .wrap(),
                )
                .child(
                    text("Insert an SD card or click Open Sony Card Folder… to browse a backup folder.")
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .wrap(),
                ),
        );
    } else {
        for (i, dc) in s.detected_cards.iter().enumerate() {
            let p = dc.path.clone();
            let mut tags = row().gap(4.0).items_center();
            if dc.has_avf_info {
                tags = tags.child(badge("AVF_INFO", accent, card_bg, k));
            }
            if dc.has_m4root {
                tags = tags.child(badge("M4ROOT", info, card_bg, k));
            }
            if dc.has_avchd {
                tags = tags.child(badge("AVCHD", info, card_bg, k));
            }
            if dc.has_dcim {
                tags = tags.child(badge("DCIM", ok, card_bg, k));
            }

            detected_col = detected_col.child(
                row()
                    .w_full()
                    .px(11.0)
                    .py(10.0)
                    .gap(10.0)
                    .items_center()
                    .radius(7.0)
                    .fill(subtle)
                    .border(1.0, border)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(
                                text(dc.path.display().to_string())
                                    .font(k.ty.body_medium)
                                    .color(k.c.text_strong)
                                    .truncate(),
                            )
                            .child(tags)
                            .child(
                                text(&dc.summary)
                                    .font(k.ty.small)
                                    .color(k.c.text_weak)
                                    .truncate(),
                            ),
                    )
                    .child(
                        Button::new("Open")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |st: &mut AppState| {
                                st.load_card_sync_or_async(p.clone(), true);
                            })
                            .build(k)
                            .key(format!("detected-open-{i}")),
                    ),
            );
        }
    }

    let mut recent_header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            text("Recent Folders")
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        );
    if !s.recent_cards.is_empty() {
        recent_header = recent_header.child(
            Button::new("Clear")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.clear_recent_cards())
                .build(k)
                .key("home-btn-clear-recent"),
        );
    } else {
        recent_header = recent_header.child(badge("0 saved", k.c.text_weak, subtle, k));
    }

    let mut recent_col = col()
        .grow(1.0)
        .min_w(0.0)
        .px(14.0)
        .py(14.0)
        .gap(10.0)
        .radius(10.0)
        .fill(card_bg)
        .border(1.0, border)
        .child(recent_header);

    if s.recent_cards.is_empty() {
        recent_col = recent_col.child(
            col()
                .w_full()
                .px(12.0)
                .py(16.0)
                .gap(4.0)
                .radius(7.0)
                .fill(subtle)
                .child(
                    text("No recent card folders yet.")
                        .font(k.ty.small)
                        .color(k.c.text_weak),
                )
                .child(
                    text("Opened folders are saved locally in your user profile, never on the memory card.")
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .wrap(),
                ),
        );
    } else {
        for (i, rp) in s.recent_cards.iter().enumerate() {
            let exists = rp.exists();
            let p_open = rp.clone();
            let mut action_row = row()
                .w_full()
                .px(11.0)
                .py(9.0)
                .gap(8.0)
                .items_center()
                .radius(7.0)
                .fill(subtle)
                .border(1.0, border)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(rp.display().to_string())
                                .font(k.ty.small_medium)
                                .color(k.c.text_strong)
                                .truncate(),
                        )
                        .child(row().child(badge(
                            if exists { "Available" } else { "Not mounted" },
                            if exists { ok } else { warn },
                            card_bg,
                            k,
                        ))),
                );
            if exists {
                action_row = action_row.child(
                    Button::new("Open")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState| {
                            st.load_card_sync_or_async(p_open.clone(), true);
                        })
                        .build(k)
                        .key(format!("recent-open-{i}")),
                );
            }
            recent_col = recent_col.child(action_row);
        }
    }

    inner = inner.child(
        row()
            .w_full()
            .gap(14.0)
            .child(detected_col)
            .child(recent_col),
    );

    // Supported Sony formats & inspection capabilities (2x3 grid).
    inner = inner.child(
        col()
            .w_full()
            .gap(8.0)
            .child(
                text("Supported Sony Structures & Capabilities")
                    .font(k.ty.body_medium)
                    .color(k.c.text_strong),
            )
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(cap_card(
                        "AVIN0001.INP / .BNP",
                        "DB",
                        "32 MiB active & shadow record store, 0x0011 paths, 0x0021 codec profiles, and 0x0032 face boxes.",
                        s,
                        k,
                    ))
                    .child(cap_card(
                        "PRV00001.BIN",
                        "INDEX",
                        "Playback quick-index tables, cross-linked media UUIDs, and timestamp lookup entries.",
                        s,
                        k,
                    ))
                    .child(cap_card(
                        "AVIN0001.INT",
                        "THUMBS",
                        "200-slot thumbnail pool inspection including allocated JPEGs and slack-space remnants.",
                        s,
                        k,
                    )),
            )
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(cap_card(
                        "M4ROOT / XAVC S",
                        "VIDEO",
                        "MEDIAPRO.XML, clip sidecars, ISO-BMFF box tree, native playback, and live rtmd KLV telemetry.",
                        s,
                        k,
                    ))
                    .child(cap_card(
                        "AVCHD / BDMV",
                        "BDMV",
                        "INDEX.BDM IDEX headers, MOVIEOBJ.BDM parsing, BCD timestamps, and folder inventory.",
                        s,
                        k,
                    ))
                    .child(cap_card(
                        "ARW2 14-bit RAW",
                        "RAW",
                        "EXIF & Sony MakerNote tags, embedded previews, 14-bit ARW2 demosaic with WB, and RGB histograms.",
                        s,
                        k,
                    )),
            ),
    );

    k.scroll_bar(
        col()
            .key("home-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .items_center()
            .fill(k.c.bg_base)
            .child(inner),
    )
}
