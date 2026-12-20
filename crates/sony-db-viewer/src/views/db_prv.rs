use rune::{Color, El, ScrollSpec, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::state::AppState;
use crate::theme;

pub fn view_db_prv(s: &AppState, k: &Kit) -> El {
    let Some(card) = &s.card else {
        return col().w_full().h_full().center().child(
            text("Open a memory card to inspect PRV00001.BIN.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };
    let Some(prv) = &card.avf_prv else {
        return col().w_full().h_full().center().child(
            text("AVF_INFO\\PRV00001.BIN was not found on this card.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };
    let h = &prv.header;
    let kv = |l: &str, v: String| {
        row()
            .w_full()
            .gap(8.0)
            .child(text(l).font(k.ty.small).color(k.c.text_weak).w(140.0))
            .child(text(v).font(k.ty.mono).color(k.c.text_strong))
    };

    let header_card = col()
        .w_full()
        .px(12.0)
        .py(12.0)
        .gap(4.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text("PRV00001.BIN Playback Quick-Index Header")
                .font(k.ty.body_medium)
                .color(k.c.text_strong),
        )
        .child(kv("DB UUID", h.db_uuid.format_hyphenated()))
        .child(kv("Total Display Items", h.total_display_items.to_string()))
        .child(kv(
            "Still Summary",
            format!(
                "{} items · {} · folder INP #{:?}",
                h.still_summary.count,
                h.still_summary.timestamp.format_iso(),
                h.still_summary.folder_inp_id
            ),
        ))
        .child(kv(
            "Video Summary",
            format!(
                "{} items · {} · folder INP #{:?}",
                h.video_summary.count,
                h.video_summary.timestamp.format_iso(),
                h.video_summary.folder_inp_id
            ),
        ))
        .child(kv("Next Display Index", h.next_display_index.to_string()));

    let mut table = col()
        .w_full()
        .px(12.0)
        .py(12.0)
        .gap(3.0)
        .radius(8.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text(format!(
                "Primary Index ({} × 36 B) + Lookup Table ({} × 12 B)",
                prv.primary_entries.len(),
                prv.lookup_entries.len()
            ))
            .font(k.ty.body_medium)
            .color(k.c.text_strong),
        );

    for e in prv.primary_entries.iter().take(100) {
        let is_sel = s.selected_prv_idx == Some(e.index);
        let inp_id = e.inp_record_id;
        let lookup = prv.lookup_entries.get(e.index);
        table = table.child(
            row()
                .key(format!("prv-{}", e.index))
                .w_full()
                .px(6.0)
                .py(3.0)
                .gap(8.0)
                .radius(4.0)
                .items_center()
                .fill(if is_sel {
                    theme::subtle_surface(s.dark)
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    text(format!("#{}", e.display_index))
                        .font(k.ty.mono)
                        .color(theme::accent_orange(s.dark))
                        .w(44.0),
                )
                .child(
                    text(format!("{:?}", e.kind))
                        .font(k.ty.small_medium)
                        .color(k.c.text_strong)
                        .w(48.0),
                )
                .child(
                    text(e.capture_local.format_iso())
                        .font(k.ty.mono)
                        .color(k.c.text_weak)
                        .w(210.0),
                )
                .child(
                    text(format!("key=0x{:08x}", e.media_key))
                        .font(k.ty.mono)
                        .color(k.c.text_weak)
                        .w(125.0),
                )
                .child(
                    text(
                        lookup
                            .map(|l| format!("lkp=0x{:08x}", l.key))
                            .unwrap_or_default(),
                    )
                    .font(k.ty.mono)
                    .color(k.c.text_weak)
                    .grow(1.0),
                )
                .child(
                    Button::new(format!("INP #{inp_id}"))
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_press(move |st: &mut AppState| st.jump_to_inp_record(inp_id))
                        .build(k),
                ),
        );
    }
    if prv.primary_entries.len() > 100 {
        table = table.child(
            text(format!(
                "Showing first 100 of {} entries.",
                prv.primary_entries.len()
            ))
            .font(k.ty.small)
            .color(k.c.text_weak),
        );
    }

    k.scroll_bar(
        col()
            .key("db-prv-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .px(16.0)
            .py(14.0)
            .gap(10.0)
            .child(header_card)
            .child(el().w_full().child(table)),
    )
}
