use rune::{El, ScrollSpec, SurfaceFit, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::{MediaKind, format_bytes};

use crate::state::{AppState, NavSection};
use crate::theme;

pub fn view_db_m4root(s: &AppState, k: &Kit) -> El {
    let Some(card) = &s.card else {
        return col().w_full().h_full().center().child(
            text("Open a memory card to inspect PRIVATE\\M4ROOT.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };
    let Some(m4) = &card.m4root else {
        return col().w_full().h_full().center().child(
            text("PRIVATE\\M4ROOT was not found on this card.")
                .font(k.ty.body)
                .color(k.c.text_weak),
        );
    };

    let kv = |l: &str, v: String| {
        row()
            .w_full()
            .gap(8.0)
            .child(text(l).font(k.ty.small).color(k.c.text_weak).w(140.0))
            .child(
                text(v)
                    .font(k.ty.mono)
                    .color(k.c.text_strong)
                    .grow(1.0)
                    .truncate(),
            )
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

    // MEDIAPRO.XML
    if let Some(mp) = &m4.media_profile {
        let mut mp_col = col()
            .w_full()
            .gap(3.0)
            .child(kv("Version", mp.version.clone()))
            .child(kv("Created", mp.created_at.clone()))
            .child(kv(
                "System",
                format!("{} ({}) · {}", mp.system_kind, mp.system_id, mp.master_version),
            ))
            .child(kv(
                "Media",
                format!("{} ({})", mp.media_kind, mp.media_id),
            ));
        for mat in &mp.materials {
            mp_col = mp_col.child(
                col()
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .gap(2.0)
                    .radius(4.0)
                    .fill(theme::subtle_surface(s.dark))
                    .child(
                        text(format!(
                            "{}  ·  {}  ·  {}  ·  {}  ·  {} frames  ·  {} ch",
                            mat.uri, mat.video_type, mat.audio_type, mat.fps, mat.dur, mat.channels
                        ))
                        .font(k.ty.mono)
                        .color(theme::accent_orange(s.dark)),
                    )
                    .child(
                        text(format!("UMID: {}", mat.umid))
                            .font(k.ty.mono)
                            .color(k.c.text_weak)
                            .truncate(),
                    ),
            );
        }
        content = content.child(section("MEDIAPRO.XML", mp_col));
    }

    // STATUS.BIN
    if let Some(sb) = &m4.status_bin {
        let hex: String = sb.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        content = content.child(section(
            "STATUS.BIN",
            text(format!("{} bytes: {hex}", sb.len()))
                .font(k.ty.mono)
                .color(k.c.text_strong),
        ));
    }

    // Sidecar XML + poster thumbnail
    for sc in &m4.sidecars {
        let n = &sc.meta;
        let mut sc_col = col()
            .w_full()
            .gap(3.0)
            .child(kv("Creation", n.creation_date.clone()))
            .child(kv(
                "Video",
                format!(
                    "{} · {}×{} {} · cap={} fmt={}",
                    n.video_codec, n.width, n.height, n.aspect_ratio, n.capture_fps, n.format_fps
                ),
            ))
            .child(kv(
                "Audio",
                format!("{} · {} ch", n.audio_codec, n.audio_channels),
            ))
            .child(kv(
                "Device",
                format!("{} {} (S/N {})", n.manufacturer, n.model_name, n.serial_no),
            ))
            .child(kv(
                "LTC Table",
                format!(
                    "tcFps={} halfStep={} · {} entries",
                    n.tc_fps,
                    n.half_step,
                    n.ltc_changes.len()
                ),
            ));
        for (kname, val) in &n.acquisition_items {
            sc_col = sc_col.child(kv(kname, val.clone()));
        }
        let video_asset = card
            .assets
            .iter()
            .enumerate()
            .find(|(_, a)| matches!(a.kind, MediaKind::VideoMp4 | MediaKind::VideoMts));
        if let Some((idx, va)) = video_asset {
            let thumb = s.thumbs.get(&va.id);
            let mut row_top = row().w_full().gap(12.0).child(el().grow(1.0).child(sc_col));
            if let Some(px) = thumb {
                row_top = row_top.child(
                    col()
                        .gap(6.0)
                        .child(
                            el().size(224.0, 126.0)
                                .radius(6.0)
                                .clip_rounded(6.0)
                                .pixels_fit(px, SurfaceFit::Fit),
                        )
                        .child(
                            Button::new("Open in Video Player")
                                .control_size(ControlSize::Small)
                                .variant(ButtonVariant::Contrast)
                                .on_press(move |st: &mut AppState| {
                                    st.selected_asset_idx = Some(idx);
                                    st.set_nav(NavSection::Viewer);
                                })
                                .build(k),
                        ),
                );
            }
            content = content.child(section(&format!("Sidecar: {}", sc.filename), row_top));
        } else {
            content = content.child(section(&format!("Sidecar: {}", sc.filename), sc_col));
        }
    }

    // MP4 Box Tree + Sony PROF + rtmd samples
    if let Some(va) = card
        .assets
        .iter()
        .find(|a| matches!(a.kind, MediaKind::VideoMp4))
        && let Some(mp4) = &va.mp4_meta
    {
        let mut box_col = col().w_full().gap(2.0);
        box_col = box_col.child(
            text(format!(
                "File: {} · Major brand: {} · Compatible: {}",
                format_bytes(mp4.file_size),
                mp4.major_brand,
                mp4.compatible_brands.join(", ")
            ))
            .font(k.ty.small)
            .color(k.c.text_weak),
        );
        for b in &mp4.boxes {
            let indent = "  ".repeat(b.depth);
            box_col = box_col.child(
                text(format!(
                    "{indent}{}  @0x{:x}  ({} B)  {}",
                    b.box_type, b.offset, b.size, b.summary
                ))
                .font(k.ty.mono)
                .color(if b.box_type == "uuid" || b.box_type == "meta" {
                    theme::accent_orange(s.dark)
                } else {
                    k.c.text_strong
                }),
            );
        }
        content = content.child(section(
            &format!("{}.MP4 ISO-BMFF Box Tree ({} boxes)", va.stem, mp4.boxes.len()),
            box_col,
        ));
    }

    k.scroll_bar(
        col()
            .key("db-m4root-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .px(16.0)
            .py(14.0)
            .child(content),
    )
}
