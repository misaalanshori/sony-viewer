use rune::{El, ScrollSpec, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::{format_bytes, format_hex_dump};

use crate::state::AppState;
use crate::theme;

pub fn view_overview(s: &AppState, k: &Kit) -> El {
    if let Some(err) = &s.error_banner {
        return col()
            .w_full()
            .h_full()
            .center()
            .gap(8.0)
            .px(24.0)
            .py(24.0)
            .child(
                text("Could not open memory card")
                    .font(k.ty.body_medium)
                    .color(theme::status_err(s.dark)),
            )
            .child(text(err).font(k.ty.body).color(k.c.text_weak).wrap());
    }

    let Some(card) = &s.card else {
        return col()
            .w_full()
            .h_full()
            .center()
            .gap(10.0)
            .px(24.0)
            .py(24.0)
            .child(
                text("Sony Image Database Viewer")
                    .font(k.ty.body_medium)
                    .color(k.c.text_strong),
            )
            .child(
                text("Click \"Open Card…\" or drop a Sony camera memory card root folder (e.g. D:\\).")
                    .font(k.ty.body)
                    .color(k.c.text_weak),
            );
    };

    let ig = &card.integrity;
    let model = card
        .m4root
        .as_ref()
        .and_then(|m| m.media_profile.as_ref())
        .map(|mp| mp.system_kind.as_str())
        .unwrap_or("Sony Camera");
    let uuid = card
        .avf_inp
        .as_ref()
        .and_then(|d| d.header.uuid)
        .map(|u| u.format_hyphenated())
        .unwrap_or_else(|| "—".into());

    let kpi_card = |label: &str, value: String, sub: String, color| {
        col()
            .grow(1.0)
            .min_w(140.0)
            .px(12.0)
            .py(12.0)
            .gap(4.0)
            .radius(8.0)
            .fill(theme::card_surface(s.dark))
            .border(1.0, theme::card_border(s.dark))
            .child(text(label).font(k.ty.small).color(k.c.text_weak))
            .child(text(value).font(k.ty.body_medium).color(color))
            .child(text(sub).font(k.ty.small).color(k.c.text_weak).truncate())
    };

    let kpi_row = row()
        .w_full()
        .gap(10.0)
        .child(kpi_card(
            "TOTAL ASSETS",
            ig.total_assets.to_string(),
            format!("{} stills · {} video", ig.still_count, ig.video_count),
            k.c.text_strong,
        ))
        .child(kpi_card(
            "RAW (.ARW) LIVE",
            ig.present_arw_count.to_string(),
            format!("{} missing ARW", ig.missing_arw_count),
            theme::status_ok(s.dark),
        ))
        .child(kpi_card(
            "DELETED .JPG IN DB",
            ig.deleted_jpg_count.to_string(),
            "Paired with live .ARW".into(),
            theme::status_warn(s.dark),
        ))
        .child(kpi_card(
            "FACE-TAGGED (0x0032)",
            ig.face_tagged_assets.to_string(),
            format!("{} total boxes", ig.total_face_boxes),
            theme::accent_orange(s.dark),
        ))
        .child(kpi_card(
            "CARD DATA",
            format_bytes(card.total_bytes),
            format!("{} files scanned", card.files.len()),
            theme::status_info(s.dark),
        ));

    // Integrity checklist card
    let check_row = |label: &str, status: Option<bool>, detail: &str| {
        let (badge, col_c) = match status {
            Some(true) => ("PASS", theme::status_ok(s.dark)),
            Some(false) => ("FAIL", theme::status_err(s.dark)),
            None => ("N/A", k.c.text_weak),
        };
        row()
            .w_full()
            .py(5.0)
            .gap(10.0)
            .items_center()
            .child(
                el().w(44.0)
                    .py(2.0)
                    .radius(4.0)
                    .center()
                    .fill(theme::subtle_surface(s.dark))
                    .child(text(badge).font(k.ty.small_medium).color(col_c)),
            )
            .child(
                text(label)
                    .font(k.ty.body_medium)
                    .color(k.c.text_strong)
                    .w(210.0),
            )
            .child(
                text(detail)
                    .font(k.ty.small)
                    .color(k.c.text_weak)
                    .shrink()
                    .truncate(),
            )
    };

    let integrity_card = col()
        .w_full()
        .px(14.0)
        .py(14.0)
        .gap(4.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text("Database Integrity Audit")
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(check_row(
            "INP / BNP Mirror Parity",
            ig.inp_bnp_parity,
            "AVIN0001.BNP matches AVIN0001.INP byte-for-byte",
        ))
        .child(check_row(
            "DB UUID Cross-Match",
            ig.uuid_inp_prv_match,
            &format!("Shared UUID: {uuid}"),
        ))
        .child(check_row(
            "Video UMID Cross-Match",
            ig.umid_all_match,
            "INP 0x0129 = MEDIAPRO.XML = C0001M01.XML = MP4 nrtm",
        ))
        .child(check_row(
            "All ARW Files Present",
            Some(ig.missing_arw_count == 0),
            &format!(
                "{} present, {} missing ({} paired JPEGs deleted on disk)",
                ig.present_arw_count, ig.missing_arw_count, ig.deleted_jpg_count
            ),
        ))
        .child(check_row(
            "Orphan Media Files",
            Some(ig.orphan_disk_files.is_empty()),
            &format!("{} unindexed files on disk", ig.orphan_disk_files.len()),
        ))
        .child(check_row(
            "Shadow / Prior DB Regions",
            Some(true),
            &format!(
                "{} historical session header(s) detected in AVIN0001.INP slack",
                ig.shadow_db_count
            ),
        ));

    // Storage breakdown bars
    let max_bucket = card
        .storage_buckets
        .iter()
        .map(|b| b.bytes)
        .max()
        .unwrap_or(1)
        .max(1);
    let mut storage_col = col()
        .w_full()
        .px(14.0)
        .py(14.0)
        .gap(8.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text("Storage Breakdown")
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        );
    for b in &card.storage_buckets {
        let pct = (b.bytes as f32 / max_bucket as f32).clamp(0.01, 1.0);
        storage_col = storage_col.child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    text(&b.label)
                        .font(k.ty.small)
                        .color(k.c.text_strong)
                        .w(150.0)
                        .truncate(),
                )
                .child(
                    row()
                        .grow(1.0)
                        .h(10.0)
                        .radius(5.0)
                        .fill(theme::subtle_surface(s.dark))
                        .child(
                            el().w_frac(pct)
                                .h(10.0)
                                .radius(5.0)
                                .fill(theme::accent_orange(s.dark)),
                        ),
                )
                .child(
                    text(format!("{} ({} files)", format_bytes(b.bytes), b.file_count))
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .w(140.0),
                ),
        );
    }

    // Complete file inventory table (click to open in Hex Inspector!)
    let mut inv_col = col()
        .w_full()
        .px(14.0)
        .py(14.0)
        .gap(4.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text(format!(
                "Card File Inventory ({} files — click any row to inspect hex)",
                card.files.len()
            ))
            .font(k.ty.body_medium)
            .color(k.c.text_strong),
        );
    for (i, f) in card.files.iter().take(25).enumerate() {
        let fp = f.full_path.clone();
        let rel = f.relative_path.clone();
        inv_col = inv_col.child(
            row()
                .key(format!("inv-{i}"))
                .w_full()
                .py(3.0)
                .px(6.0)
                .radius(4.0)
                .gap(8.0)
                .items_center()
                .on_press(move |st: &mut AppState| st.open_hex_file(fp.clone(), rel.clone(), 0))
                .child(
                    text(&f.relative_path)
                        .font(k.ty.small)
                        .color(k.c.text_strong)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text(&f.category)
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .w(140.0)
                        .truncate(),
                )
                .child(
                    text(format_bytes(f.size))
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .w(88.0),
                ),
        );
    }
    if card.files.len() > 25 {
        inv_col = inv_col.child(
            text(format!(
                "… and {} more files (use Hex Inspector or Media Gallery to browse all)",
                card.files.len() - 25
            ))
            .font(k.ty.small)
            .color(k.c.text_weak),
        );
    }

    k.scroll_bar(
        col()
            .key("overview-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .px(16.0)
            .py(16.0)
            .gap(12.0)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        col()
                            .gap(2.0)
                            .child(
                                text(format!("{model} Memory Card"))
                                    .font(k.ty.body_medium)
                                    .color(k.c.text_strong),
                            )
                            .child(
                                text(format!(
                                    "Root: {}  ·  DB UUID: {uuid}",
                                    card.root.display()
                                ))
                                .font(k.ty.small)
                                .color(k.c.text_weak),
                            ),
                    ),
            )
            .child(kpi_row)
            .child(integrity_card)
            .child(storage_col)
            .child(inv_col),
    )
}

pub fn view_hex_inspector(s: &AppState, k: &Kit) -> El {
    let header = row()
        .w_full()
        .px(12.0)
        .py(12.0)
        .gap(8.0)
        .items_center()
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .radius(8.0)
        .child(
            col()
                .grow(1.0)
                .gap(2.0)
                .child(
                    text(if s.hex_file_label.is_empty() {
                        "No file selected"
                    } else {
                        &s.hex_file_label
                    })
                    .font(k.ty.body_medium)
                    .color(k.c.text_strong)
                    .truncate(),
                )
                .child(
                    text(match &s.hex_slice {
                        Some(hs) => format!(
                            "Offset 0x{:08x} / {} bytes ({})",
                            hs.offset,
                            hs.total_size,
                            format_bytes(hs.total_size)
                        ),
                        None => "Select a file from Overview or below".into(),
                    })
                    .font(k.ty.small)
                    .color(k.c.text_weak),
                ),
        )
        .child(
            Button::new("-512 B")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.step_hex_offset(-512))
                .build(k),
        )
        .child(
            Button::new("+512 B")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.step_hex_offset(512))
                .build(k),
        )
        .child(
            Button::new("+64 KiB")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.step_hex_offset(65536))
                .build(k),
        );

    let dump_text = match (&s.hex_error, &s.hex_slice) {
        (Some(err), _) => format!("Error reading slice: {err}"),
        (None, Some(hs)) => format_hex_dump(hs.offset, &hs.bytes),
        (None, None) => "Open a memory card and select a file to inspect its raw bytes.".into(),
    };

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .py(16.0)
        .gap(10.0)
        .child(header)
        .child(
            k.scroll_bar(
                col()
                    .key("hex-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .px(12.0)
                    .py(12.0)
                    .radius(8.0)
                    .fill(theme::card_surface(s.dark))
                    .border(1.0, theme::card_border(s.dark))
                    .child(
                        text(dump_text)
                            .font(k.ty.mono)
                            .color(k.c.text_strong)
                            .wrap(),
                    ),
            ),
        )
}
