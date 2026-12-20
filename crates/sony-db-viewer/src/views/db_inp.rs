use rune::{Color, El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::avf_inp::{InpRecord, InpRecordBody};
use sony_card::{SonyTimestamp, format_bytes, format_duration_ms};

use crate::state::{AppState, NavSection};
use crate::theme;

pub fn view_db_inp(s: &AppState, k: &Kit) -> El {
    let Some(card) = &s.card else {
        return empty_msg("Open a memory card to inspect AVIN0001.INP / .BNP.", k);
    };
    let Some(db) = &card.avf_inp else {
        return empty_msg("AVF_INFO\\AVIN0001.INP was not found on this card.", k);
    };
    let hdr = &db.header;
    let tz = hdr.timezone_offset_min.unwrap_or(0);

    let kv = |l: &str, v: String| {
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(text(l).font(k.ty.small).color(k.c.text_weak).w(128.0))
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

    // Header summary
    let mut hdr_rows = col()
        .w_full()
        .gap(3.0)
        .child(kv(
            "Version",
            format!("{}.0x{:04x}", hdr.version_major, hdr.version_minor),
        ))
        .child(kv(
            "UUID",
            hdr.uuid
                .map(|u| u.format_hyphenated())
                .unwrap_or_else(|| "—".into()),
        ))
        .child(kv(
            "Created (local)",
            hdr.created_utc_raw
                .map(|t| SonyTimestamp::from_avf_epoch_1972_utc_as_local(t, tz).format_iso())
                .unwrap_or_else(|| "—".into()),
        ))
        .child(kv(
            "Modified (local)",
            hdr.modified_utc_raw
                .map(|t| SonyTimestamp::from_avf_epoch_1972_utc_as_local(t, tz).format_iso())
                .unwrap_or_else(|| "—".into()),
        ))
        .child(kv("Timezone", format!("{tz:+} min")))
        .child(kv(
            "BNP Parity",
            match db.bnp_matches {
                Some(true) => "IDENTICAL (byte-for-byte)".into(),
                Some(false) => "MISMATCH".into(),
                None => "No .BNP file".into(),
            },
        ))
        .child(kv(
            "Root Directories",
            hdr.root_dirs
                .iter()
                .map(|d| format!("{}={}", d.dir_id, d.name))
                .collect::<Vec<_>>()
                .join(", "),
        ));
    if let Some(pool) = &hdr.slot_pool {
        hdr_rows = hdr_rows.child(kv(
            "Slot Pool",
            format!(
                "{} B/slot · {} used · bitmap #{} · max {}",
                pool.slot_size, pool.used_slots, pool.bitmap_record_id, pool.max_entries
            ),
        ));
    }
    if let Some(tf) = &hdr.thumbnail_file {
        hdr_rows = hdr_rows.child(kv(
            "INT Descriptor",
            format!(
                "{} ({}×{}, {} B/slot, bitmap #{})",
                tf.filename, tf.width, tf.height, tf.slot_bytes, tf.bitmap_record_id
            ),
        ));
    }

    // Codec profiles table (0x0021)
    let mut prof_col = col().w_full().gap(4.0);
    for (i, p) in db.profiles().iter().enumerate() {
        prof_col = prof_col.child(
            row()
                .w_full()
                .py(3.0)
                .px(6.0)
                .radius(4.0)
                .fill(theme::subtle_surface(s.dark))
                .gap(12.0)
                .items_center()
                .child(
                    text(format!("Profile #{}", i + 1))
                        .font(k.ty.small_medium)
                        .color(theme::accent_orange(s.dark))
                        .w(78.0),
                )
                .child(
                    text(format!("{} {}×{}", p.video_fourcc, p.width, p.height))
                        .font(k.ty.mono)
                        .color(k.c.text_strong)
                        .w(180.0),
                )
                .child(
                    text(if p.audio_fourcc.is_empty() {
                        "—".into()
                    } else {
                        format!(
                            "{} {} Hz {} ch",
                            p.audio_fourcc, p.audio_sample_rate, p.audio_channels
                        )
                    })
                    .font(k.ty.mono)
                    .color(k.c.text_weak),
                ),
        );
    }

    // Record counts & type filter bar
    let counts = db.record_counts_by_type();
    let mut filter_bar = row().w_full().gap(6.0).items_center();
    filter_bar = filter_bar.child(
        Button::new(format!("All ({})", db.records.len()))
            .control_size(ControlSize::Small)
            .variant(if s.inp_type_filter.is_none() {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Ghost
            })
            .on_press(|st: &mut AppState| st.inp_type_filter = None)
            .build(k),
    );
    for (&rtype, &cnt) in &counts {
        let active = s.inp_type_filter == Some(rtype);
        filter_bar = filter_bar.child(
            Button::new(format!("{} ({cnt})", rec_type_label(rtype)))
                .control_size(ControlSize::Small)
                .variant(if active {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Ghost
                })
                .on_press(move |st: &mut AppState| st.inp_type_filter = Some(rtype))
                .build(k),
        );
    }

    // Record list + detail split
    let filtered: Vec<&InpRecord> = db
        .records
        .values()
        .filter(|r| s.inp_type_filter.is_none_or(|t| r.rec_type == t))
        .collect();
    let selected_rec = s
        .selected_inp_id
        .and_then(|id| db.records.get(&id))
        .or_else(|| filtered.first().copied());

    let mut list_col = col().w_full().gap(2.0);
    for rec in filtered.iter().take(120) {
        let rid = rec.id;
        let is_sel = selected_rec.is_some_and(|sr| sr.id == rid);
        let summary = summarize_record(rec);
        list_col = list_col.child(
            row()
                .key(format!("inp-row-{rid}"))
                .w_full()
                .px(8.0)
                .py(4.0)
                .gap(8.0)
                .radius(4.0)
                .items_center()
                .fill(if is_sel {
                    theme::subtle_surface(s.dark)
                } else {
                    Color::TRANSPARENT
                })
                .on_press(move |st: &mut AppState| st.selected_inp_id = Some(rid))
                .child(
                    text(format!("#{rid:<4}"))
                        .font(k.ty.mono)
                        .color(if is_sel {
                            theme::accent_orange(s.dark)
                        } else {
                            k.c.text_weak
                        })
                        .w(52.0),
                )
                .child(
                    text(format!("0x{:04x}", rec.rec_type))
                        .font(k.ty.mono)
                        .color(theme::status_info(s.dark))
                        .w(58.0),
                )
                .child(
                    text(summary)
                        .font(k.ty.small)
                        .color(k.c.text_strong)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text(format!("{}B", rec.raw_length))
                        .font(k.ty.small)
                        .color(k.c.text_weak),
                ),
        );
    }
    if filtered.len() > 120 {
        list_col = list_col.child(
            text(format!(
                "Showing first 120 of {} matching records (filter by type to narrow).",
                filtered.len()
            ))
            .font(k.ty.small)
            .color(k.c.text_weak),
        );
    }

    let detail_panel = match selected_rec {
        Some(rec) => render_record_detail(rec, s, k),
        None => text("Select a record").font(k.ty.small).color(k.c.text_weak),
    };

    // Shadow DB regions
    let mut shadow_col = col().w_full().gap(4.0);
    if db.shadow_regions.is_empty() {
        shadow_col = shadow_col.child(
            text("No shadow/historical DB headers found.")
                .font(k.ty.small)
                .color(k.c.text_weak),
        );
    } else {
        for sr in &db.shadow_regions {
            let off = sr.offset;
            let inp_path = card.root.join("AVF_INFO").join("AVIN0001.INP");
            shadow_col = shadow_col.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(format!(
                            "0x{off:08x}  v{}.0x{:04x}  UUID {}  Modified {}",
                            sr.version_major,
                            sr.version_minor,
                            sr.uuid
                                .map(|u| u.format_hyphenated())
                                .unwrap_or_else(|| "—".into()),
                            sr.modified_utc
                                .map(|t| t.format_iso())
                                .unwrap_or_else(|| "—".into()),
                        ))
                        .font(k.ty.mono)
                        .color(theme::status_warn(s.dark))
                        .grow(1.0)
                        .truncate(),
                    )
                    .child(
                        Button::new("Inspect Hex")
                            .control_size(ControlSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_press(move |st: &mut AppState| {
                                st.open_hex_file(inp_path.clone(), "AVF_INFO\\AVIN0001.INP".into(), off);
                            })
                            .build(k),
                    ),
            );
        }
    }

    k.scroll_bar(
        col()
            .key("db-inp-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .px(16.0)
            .py(14.0)
            .gap(10.0)
            .child(section("AVIN0001.INP / .BNP Header", hdr_rows))
            .child(section("0x0021 Codec Profiles", prof_col))
            .child(section(
                "Shadow / Historical Database Sessions",
                shadow_col,
            ))
            .child(
                col()
                    .w_full()
                    .px(12.0)
                    .py(12.0)
                    .gap(8.0)
                    .radius(8.0)
                    .fill(theme::card_surface(s.dark))
                    .border(1.0, theme::card_border(s.dark))
                    .child(
                        text(format!("Active Record Browser ({} shown)", filtered.len()))
                            .font(k.ty.body_medium)
                            .color(k.c.text_strong),
                    )
                    .child(filter_bar)
                    .child(
                        row()
                            .w_full()
                            .gap(10.0)
                            .child(
                                k.scroll_bar(
                                    col()
                                        .key("db-inp-list-scroll")
                                        .grow(1.2)
                                        .min_w(0.0)
                                        .h(340.0)
                                        .scroll(ScrollSpec { stick_bottom: false })
                                        .pr(8.0)
                                        .child(list_col),
                                ),
                            )
                            .child(
                                k.scroll_bar(
                                    col()
                                        .key("db-inp-detail-scroll")
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .h(340.0)
                                        .scroll(ScrollSpec { stick_bottom: false })
                                        .px(10.0)
                                        .py(8.0)
                                        .radius(6.0)
                                        .fill(theme::subtle_surface(s.dark))
                                        .child(detail_panel),
                                ),
                            ),
                    ),
            ),
    )
}

fn render_record_detail(rec: &InpRecord, s: &AppState, k: &Kit) -> El {
    let mut c = col()
        .w_full()
        .gap(4.0)
        .child(
            text(format!(
                "Record #{}  (0x{:04x} · {})",
                rec.id,
                rec.rec_type,
                rec_type_label(rec.rec_type)
            ))
            .font(k.ty.small_medium)
            .color(theme::accent_orange(s.dark)),
        )
        .child(
            text(format!(
                "parent={} · subtype=0x{:04x} · len={}B · blocks={}",
                rec.parent_id, rec.subtype, rec.raw_length, rec.block_count
            ))
            .font(k.ty.mono)
            .color(k.c.text_weak),
        );

    match &rec.body {
        InpRecordBody::Root(r) => {
            c = c.child(
                text(format!("Children: {:?}", r.child_ids))
                    .font(k.ty.mono)
                    .color(k.c.text_strong)
                    .wrap(),
            );
        }
        InpRecordBody::Category(cat) => {
            c = c.child(
                text(format!(
                    "Item count: {:?} · Children: {:?}",
                    cat.item_count,
                    &cat.child_ids[..cat.child_ids.len().min(16)]
                ))
                .font(k.ty.mono)
                .color(k.c.text_strong)
                .wrap(),
            );
        }
        InpRecordBody::Timeline(tl) => {
            c = c.child(
                text(format!("Children: {:?}", tl.child_ids))
                    .font(k.ty.mono)
                    .color(k.c.text_strong)
                    .wrap(),
            );
        }
        InpRecordBody::Media(m) => {
            let tz = m.timezone_offset_min.unwrap_or(0);
            c = c
                .child(
                    text(format!("Path: [root {}] {}", m.root_dir_id, m.relative_path))
                        .font(k.ty.mono)
                        .color(k.c.text_strong),
                )
                .child(
                    text(format!(
                        "Size: {} ({}) · Duration: {} · Profile #{}",
                        format_bytes(m.file_size),
                        m.file_size,
                        format_duration_ms(m.duration_ms),
                        m.profile_index
                    ))
                    .font(k.ty.small)
                    .color(k.c.text_strong),
                )
                .child(
                    text(format!(
                        "Captured: {}",
                        SonyTimestamp::from_avf_epoch_1972(m.capture_local_raw, Some(tz))
                            .format_iso()
                    ))
                    .font(k.ty.small)
                    .color(k.c.text_weak),
                );
            let mut jump = row().gap(6.0);
            if let Some(raw_id) = m.linked_raw_id {
                jump = jump.child(
                    Button::new(format!("RAW #{raw_id}"))
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_press(move |st: &mut AppState| st.selected_inp_id = Some(raw_id))
                        .build(k),
                );
            }
            if let Some(jpg_id) = m.linked_jpeg_id {
                jump = jump.child(
                    Button::new(format!("JPG #{jpg_id}"))
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_press(move |st: &mut AppState| st.selected_inp_id = Some(jpg_id))
                        .build(k),
                );
            }
            if let Some(mid) = m.metadata_record_id {
                jump = jump.child(
                    Button::new(format!("Faces #{mid}"))
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_press(move |st: &mut AppState| st.selected_inp_id = Some(mid))
                        .build(k),
                );
            }
            if let Some(stem) = std::path::Path::new(&m.relative_path)
                .file_stem()
                .and_then(|x| x.to_str())
                .map(|x| x.to_string())
            {
                jump = jump.child(
                    Button::new("Open Media")
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Contrast)
                        .on_press(move |st: &mut AppState| {
                            if st.select_by_stem(&stem) {
                                st.set_nav(NavSection::Viewer);
                            }
                        })
                        .build(k),
                );
            }
            c = c.child(jump);
        }
        InpRecordBody::Bitmap(b) => {
            c = c.child(
                text(format!(
                    "Bitmap bytes: {} · Set bits: {}",
                    b.total_bytes, b.set_bit_count
                ))
                .font(k.ty.mono)
                .color(k.c.text_strong),
            );
        }
        InpRecordBody::SceneMetadata(sm) => {
            c = c.child(
                text(format!(
                    "Sig: {} · timescale={} · faces={}",
                    sm.signature,
                    sm.timescale,
                    sm.faces.len()
                ))
                .font(k.ty.mono)
                .color(k.c.text_strong),
            );
            for (i, f) in sm.faces.iter().take(12).enumerate() {
                c = c.child(
                    text(format!(
                        "  [{}] pts={} ({},{}) {}×{} score={}",
                        i + 1,
                        f.pts,
                        f.x,
                        f.y,
                        f.width,
                        f.height,
                        f.score_or_id
                    ))
                    .font(k.ty.mono)
                    .color(k.c.text_weak),
                );
            }
        }
        _ => {}
    }

    if !rec.raw_tlvs.is_empty() {
        c = c.child(
            text(format!("TLVs ({}):", rec.raw_tlvs.len()))
                .font(k.ty.small_medium)
                .color(k.c.text_weak),
        );
        for t in rec.raw_tlvs.iter().take(8) {
            c = c.child(
                text(format!("  tag 0x{:04x} ({} B)", t.tag, t.value.len()))
                    .font(k.ty.mono)
                    .color(k.c.text_weak),
            );
        }
    }
    c
}

fn rec_type_label(t: u16) -> &'static str {
    match t {
        0x0001 => "Root",
        0x0002 => "Category",
        0x0004 => "Timeline",
        0x0011 => "Media",
        0x0021 => "Profiles",
        0x0024 => "Bitmap",
        0x0032 => "Faces",
        _ => "Other",
    }
}

fn summarize_record(rec: &InpRecord) -> String {
    match &rec.body {
        InpRecordBody::Root(r) => format!("root ({} children)", r.child_ids.len()),
        InpRecordBody::Category(c) => format!(
            "sub=0x{:04x} items={:?} ({} kids)",
            rec.subtype,
            c.item_count,
            c.child_ids.len()
        ),
        InpRecordBody::Timeline(t) => format!("timeline ({} children)", t.child_ids.len()),
        InpRecordBody::Media(m) => m.relative_path.clone(),
        InpRecordBody::ProfileTable(p) => format!("{} codec profiles", p.len()),
        InpRecordBody::Bitmap(b) => format!("{} B ({} bits set)", b.total_bytes, b.set_bit_count),
        InpRecordBody::SceneMetadata(s) => format!("{} ({} faces)", s.signature, s.faces.len()),
        InpRecordBody::Unknown(v) => format!("{} raw bytes", v.len()),
    }
}

fn empty_msg(msg: &str, k: &Kit) -> El {
    col()
        .w_full()
        .h_full()
        .center()
        .child(text(msg).font(k.ty.body).color(k.c.text_weak))
}
