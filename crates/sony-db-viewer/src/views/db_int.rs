use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::format_bytes;

use crate::state::AppState;
use crate::theme;

pub fn view_db_int(s: &AppState, k: &Kit) -> El {
    let Some(card) = &s.card else {
        return col().w_full().h_full().center().child(
            text("Open a memory card to inspect AVIN0001.INT.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };
    let Some(int_db) = &card.avf_int else {
        return col().w_full().h_full().center().child(
            text("AVF_INFO\\AVIN0001.INT was not found on this card.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };
    let int_path = card.root.join("AVF_INFO").join("AVIN0001.INT");

    let summary = col()
        .w_full()
        .px(12.0)
        .py(12.0)
        .gap(4.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text("AVIN0001.INT Thumbnail Pool")
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(
            text(format!(
                "Size: {}  ·  Geometry: {}×{} px  ·  {} B/slot  ·  {} total slots  ·  {} allocated",
                format_bytes(int_db.total_file_bytes),
                int_db.thumb_width,
                int_db.thumb_height,
                int_db.slot_bytes,
                int_db.total_slots,
                int_db.allocated_count
            ))
            .font(k.ty.mono)
            .color(k.c.text_strong),
        )
        .child(
            text(if int_db.allocated_count == 0 {
                "Bitmap #2310 has 0 allocated thumbnail slots. The camera is currently reading thumbnails directly from media files; non-zero regions below are unallocated slack remnants from prior sessions."
            } else {
                "Extracted JPEG thumbnails from bitmap-allocated slots below."
            })
            .font(k.ty.small)
            .color(k.c.text_weak)
            .wrap(),
        );

    let mut slack_col = col()
        .w_full()
        .px(12.0)
        .py(12.0)
        .gap(6.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text(format!(
                "Unallocated / Slack Regions ({})",
                int_db.slack_regions.len()
            ))
            .font(k.ty.body_medium)
            .color(k.c.text_strong),
        );
    for r in &int_db.slack_regions {
        let off = r.offset;
        let p = int_path.clone();
        slack_col = slack_col.child(
            row()
                .w_full()
                .px(8.0)
                .py(5.0)
                .gap(8.0)
                .radius(4.0)
                .fill(theme::subtle_surface(s.dark))
                .items_center()
                .child(
                    text(format!("0x{off:08x}"))
                        .font(k.ty.mono)
                        .color(theme::accent_orange(s.dark))
                        .w(96.0),
                )
                .child(
                    text(format_bytes(r.length))
                        .font(k.ty.mono)
                        .color(k.c.text_weak)
                        .w(88.0),
                )
                .child(
                    text(&r.signature)
                        .font(k.ty.small)
                        .color(k.c.text_strong)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    Button::new("Inspect Hex")
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_press(move |st: &mut AppState| {
                            st.open_hex_file(p.clone(), "AVF_INFO\\AVIN0001.INT".into(), off);
                        })
                        .build(k),
                ),
        );
    }

    k.scroll_bar(
        col()
            .key("db-int-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .px(16.0)
            .py(14.0)
            .gap(10.0)
            .child(summary)
            .child(slack_col),
    )
}
