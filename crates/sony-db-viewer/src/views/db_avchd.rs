use rune::{El, ScrollSpec, col, row, text};
use rune_kit::Kit;
use sony_card::format_bytes;

use crate::state::AppState;
use crate::theme;

pub fn view_db_avchd(s: &AppState, k: &Kit) -> El {
    let Some(card) = &s.card else {
        return col().w_full().h_full().center().child(
            text("Open a memory card to inspect PRIVATE\\AVCHD\\BDMV.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };
    let Some(av) = &card.avchd else {
        return col().w_full().h_full().center().child(
            text("PRIVATE\\AVCHD\\BDMV was not found on this card.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };

    let kv = |l: &str, v: String| {
        row()
            .w_full()
            .gap(8.0)
            .child(text(l).font(k.ty.small).color(k.c.text_weak).w(160.0))
            .child(text(v).font(k.ty.mono).color(k.c.text_strong))
    };
    let section = |title: &str, body: El| {
        col()
            .w_full()
            .px(12.0)
            .py(12.0)
            .gap(6.0)
            .radius(8.0)
            .fill(theme::card_surface(s.dark))
            .border(1.0, theme::card_border(s.dark))
            .child(
                text(title)
                    .font(k.ty.body_medium)
                    .color(k.c.text_strong),
            )
            .child(body)
    };

    let mut content = col().w_full().gap(10.0);

    if let Some(idx) = &av.index_bdm {
        let mut c = col()
            .w_full()
            .gap(3.0)
            .child(kv("Magic", idx.magic.clone()))
            .child(kv("File Size", format_bytes(idx.total_file_bytes)))
            .child(kv("Indexes Start", format!("0x{:x}", idx.indexes_start)))
            .child(kv("ExtData Start", format!("0x{:x}", idx.ext_data_start)));
        for ext in &idx.extensions {
            c = c.child(
                col()
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .gap(2.0)
                    .radius(4.0)
                    .fill(theme::subtle_surface(s.dark))
                    .child(
                        text(format!(
                            "Extension {} (id1=0x{:04x}, id2=0x{:04x}) @0x{:x} ({} B)",
                            ext.magic, ext.id1, ext.id2, ext.offset, ext.length
                        ))
                        .font(k.ty.mono)
                        .color(theme::accent_orange(s.dark)),
                    )
                    .child(kv(
                        "Maker ID / Model",
                        format!(
                            "0x{:04x} / 0x{:04x}",
                            ext.maker_id.unwrap_or(0),
                            ext.maker_model_code.unwrap_or(0)
                        ),
                    ))
                    .child(kv(
                        "Device Tag",
                        ext.device_tag.clone().unwrap_or_else(|| "—".into()),
                    ))
                    .child(kv(
                        "BCD Timestamp",
                        ext.timestamp
                            .map(|t| t.format_iso())
                            .unwrap_or_else(|| "—".into()),
                    )),
            );
        }
        content = content.child(section("INDEX.BDM", c));
    }

    if let Some(mobj) = &av.movie_obj_bdm {
        let c = col()
            .w_full()
            .gap(3.0)
            .child(kv("Magic", mobj.magic.clone()))
            .child(kv("File Size", format_bytes(mobj.total_file_bytes)))
            .child(kv(
                "BCD Timestamp",
                mobj.timestamp
                    .map(|t| t.format_iso())
                    .unwrap_or_else(|| "—".into()),
            ));
        content = content.child(section("MOVIEOBJ.BDM", c));
    }

    let dirs = col()
        .w_full()
        .gap(3.0)
        .child(kv("CLIPINF files", av.clipinf_files.len().to_string()))
        .child(kv("PLAYLIST files", av.playlist_files.len().to_string()))
        .child(kv("STREAM files", av.stream_files.len().to_string()));
    content = content.child(section("AVCHD Folders", dirs));

    k.scroll_bar(
        col()
            .key("db-avchd-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .px(16.0)
            .py(14.0)
            .child(content),
    )
}
