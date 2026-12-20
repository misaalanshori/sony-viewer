use rune::{Color, El, ScrollSpec, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::arw::RgbHistogram;
use sony_card::{MediaKind, OnDiskStatus, format_bytes, format_duration_ms};

use crate::state::{AppState, NavSection};
use crate::theme;

pub fn view_inspector(s: &AppState, k: &Kit) -> El {
    let Some(asset) = s.selected_asset() else {
        return col()
            .w_full()
            .h_full()
            .center()
            .px(14.0)
            .child(
                text("Select an image or video to inspect its EXIF, database links, and histogram.")
                    .font(k.ty.small)
                    .color(k.c.text_weak)
                    .wrap(),
            );
    };

    let kv = |label: &str, value: String| {
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                text(label)
                    .font(k.ty.small)
                    .color(k.c.text_weak)
                    .w(112.0)
                    .truncate(),
            )
            .child(
                text(value)
                    .font(k.ty.small)
                    .color(k.c.text_strong)
                    .grow(1.0)
                    .truncate(),
            )
    };

    let section_box = |title: &str, body: El| {
        col()
            .w_full()
            .px(10.0)
            .py(10.0)
            .gap(5.0)
            .radius(6.0)
            .fill(theme::card_surface(s.dark))
            .border(1.0, theme::card_border(s.dark))
            .child(
                text(title)
                    .font(k.ty.small_medium)
                    .color(theme::accent_orange(s.dark)),
            )
            .child(body)
    };

    // Quick actions
    let mut actions = row().w_full().gap(6.0).child(
        Button::new(if matches!(asset.kind, MediaKind::VideoMp4 | MediaKind::VideoMts) {
            "Play Video"
        } else {
            "Open Lightbox"
        })
        .control_size(ControlSize::Small)
        .variant(ButtonVariant::Contrast)
        .on_press(|st: &mut AppState| st.set_nav(NavSection::Viewer))
        .build(k),
    );
    if let Some(p) = asset.primary_path() {
        let pbuf = p.to_path_buf();
        actions = actions.child(
            Button::new("Reveal")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(move |_st: &mut AppState| {
                    let _ = rune::reveal_path(&pbuf);
                })
                .build(k),
        );
    }

    // Status & pairing box
    let mut file_rows = col().w_full().gap(3.0);
    file_rows = file_rows.child(kv("Asset", asset.stem.clone()));
    file_rows = file_rows.child(kv("Captured", asset.timestamp.format_iso()));
    if let Some(st) = asset.raw_status {
        file_rows = file_rows.child(kv(
            "ARW on disk",
            format!(
                "{:?} ({})",
                st,
                asset
                    .raw_disk_size
                    .map(format_bytes)
                    .unwrap_or_else(|| "—".into())
            ),
        ));
    }
    if let Some(st) = asset.jpeg_status {
        let label = if st == OnDiskStatus::Missing {
            "Deleted on disk"
        } else {
            "Present"
        };
        file_rows = file_rows.child(kv(
            "JPG in DB",
            format!(
                "{label} ({})",
                asset
                    .jpeg_db_size
                    .map(format_bytes)
                    .unwrap_or_else(|| "—".into())
            ),
        ));
    }
    if let Some(st) = asset.video_status {
        file_rows = file_rows.child(kv(
            "MP4 on disk",
            format!(
                "{:?} · {} · {}",
                st,
                format_duration_ms(asset.duration_ms),
                asset
                    .video_disk_size
                    .map(format_bytes)
                    .unwrap_or_else(|| "—".into())
            ),
        ));
    }

    // Database cross-links (clickable!)
    let mut db_links = col().w_full().gap(4.0);
    if let Some(id) = asset.inp_jpeg_id {
        db_links = db_links.child(
            Button::new(format!("INP JPG Record #{id}"))
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(move |st: &mut AppState| st.jump_to_inp_record(id))
                .build(k),
        );
    }
    if let Some(id) = asset.inp_raw_id {
        db_links = db_links.child(
            Button::new(format!("INP ARW Record #{id}"))
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(move |st: &mut AppState| st.jump_to_inp_record(id))
                .build(k),
        );
    }
    if let Some(id) = asset.inp_video_id {
        db_links = db_links.child(
            Button::new(format!("INP Video Record #{id}"))
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(move |st: &mut AppState| st.jump_to_inp_record(id))
                .build(k),
        );
    }
    if let Some(id) = asset.metadata_record_id {
        db_links = db_links.child(
            Button::new(format!("INP 0x0032 Face #{id} ({})", asset.faces.len()))
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(move |st: &mut AppState| st.jump_to_inp_record(id))
                .build(k),
        );
    }
    if let Some(pidx) = asset.prv_index {
        db_links = db_links.child(
            Button::new(format!(
                "PRV Entry #{pidx} (disp {})",
                asset.display_index.unwrap_or(0)
            ))
            .control_size(ControlSize::Small)
            .variant(ButtonVariant::Ghost)
            .on_press(move |st: &mut AppState| st.jump_to_prv_entry(pidx))
            .build(k),
        );
    }

    let mut content = col()
        .w_full()
        .gap(8.0)
        .child(actions)
        .child(section_box("File & Pair Status", file_rows));

    // RGB Histogram
    if let Some(hist) = s.active_histogram(&asset.id) {
        content = content.child(section_box("RGB Histogram", render_histogram(hist, s.dark)));
    }

    // EXIF & Sensor (for ARWs)
    if let Some(m) = s.arw_metas.get(&asset.id) {
        let exif_col = col()
            .w_full()
            .gap(3.0)
            .child(kv("Camera", format!("{} {}", m.make, m.model)))
            .child(kv("Firmware", m.software.clone()))
            .child(kv("Lens", m.lens_model.clone()))
            .child(kv(
                "Focal",
                format!(
                    "{} ({}mm eq)",
                    m.focal_length,
                    m.focal_length_35mm
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "—".into())
                ),
            ))
            .child(kv(
                "Exposure",
                format!("{} · {} · {}", m.exposure_time, m.f_number, m.exposure_bias),
            ))
            .child(kv(
                "ISO",
                m.iso.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
            ))
            .child(kv("Orientation", format!("EXIF {}", m.orientation)))
            .child(kv("Artist", m.artist.clone()))
            .child(kv(
                "XMP Rating",
                m.xmp_rating
                    .map(|v| format!("{v} ★"))
                    .unwrap_or_else(|| "—".into()),
            ));
        content = content.child(section_box("EXIF & Exposure", exif_col));

        let sensor_col = col()
            .w_full()
            .gap(3.0)
            .child(kv("Sensor", format!("{}×{}", m.raw_width, m.raw_height)))
            .child(kv(
                "Active Crop",
                format!(
                    "{}×{} @ ({},{})",
                    m.crop_size.0, m.crop_size.1, m.crop_origin.0, m.crop_origin.1
                ),
            ))
            .child(kv(
                "Format",
                format!("{}-bit ARW2 ({})", m.bits_per_sample, m.compression),
            ))
            .child(kv("Black / White", format!("{:?} / {}", m.black_level, m.white_level)))
            .child(kv("WB RGGB", format!("{:?}", m.wb_rggb_levels)))
            .child(kv("Tone Curve", format!("{:?}", m.tone_curve)));
        content = content.child(section_box("Sensor & ARW2", sensor_col));

        let prof = &m.raw_profile;
        let lp = &prof.lens_profile;
        let cm_str = prof
            .color_matrix
            .map(|c| format!("[{},{},{} …]", c[0], c[1], c[2]))
            .unwrap_or_else(|| "None".into());
        let lut_str = prof
            .tone_lut
            .as_ref()
            .map(|l| format!("{} knots", l.input.len()))
            .unwrap_or_else(|| "None".into());
        let vig_str = if lp.vignetting_knots.is_empty() {
            "None".into()
        } else {
            let max_v = lp.vignetting_knots.iter().copied().max().unwrap_or(0);
            format!("0x7032 · {} knots (max {max_v})", lp.vignetting_knots.len())
        };
        let dist_str = if lp.distortion_knots.is_empty() {
            "None".into()
        } else {
            let end_v = lp.distortion_knots.last().copied().unwrap_or(0);
            format!("0x7037 · {} knots (end {end_v})", lp.distortion_knots.len())
        };
        let ca_str = if lp.ca_red_knots.is_empty() && lp.ca_blue_knots.is_empty() {
            "None".into()
        } else {
            format!(
                "0x7035 · {} R / {} B knots",
                lp.ca_red_knots.len(),
                lp.ca_blue_knots.len()
            )
        };
        let style_str = format!(
            "{} · DRO {}",
            prof.creative_style.as_deref().unwrap_or("—"),
            prof.dro_mode
                .map(|d| d.to_string())
                .unwrap_or_else(|| "—".into())
        );
        let prof_col = col()
            .w_full()
            .gap(3.0)
            .child(kv("Color Matrix", cm_str))
            .child(kv("Tone / DRO LUT", lut_str))
            .child(kv("WB Presets", format!("{} embedded", prof.wb_presets.len())))
            .child(kv("Vignetting", vig_str))
            .child(kv("Distortion", dist_str))
            .child(kv("Chromatic Ab.", ca_str))
            .child(kv("Creative / DRO", style_str));
        content = content.child(section_box("Sony SR2 & Lens Profile", prof_col));

        if !m.maker_note.tags.is_empty() {
            let mut mn_col = col().w_full().gap(2.0);
            for (tag, val) in m.maker_note.tags.iter().take(12) {
                mn_col = mn_col.child(kv(tag, val.clone()));
            }
            content = content.child(section_box("Sony MakerNote", mn_col));
        }
    }

    // Video metadata summary
    if let Some(mp4) = &asset.mp4_meta {
        let mut v_col = col().w_full().gap(3.0);
        v_col = v_col.child(kv("Brand", mp4.major_brand.clone()));
        if let Some(p) = &mp4.sony_prof {
            v_col = v_col.child(kv(
                "Video",
                format!(
                    "{} {}×{}",
                    p.video_fourcc.as_deref().unwrap_or("—"),
                    p.video_width.unwrap_or(0),
                    p.video_height.unwrap_or(0)
                ),
            ));
            v_col = v_col.child(kv(
                "Audio",
                format!(
                    "{} {} Hz {} ch",
                    p.audio_fourcc.as_deref().unwrap_or("—"),
                    p.audio_sample_rate.unwrap_or(0),
                    p.audio_channels.unwrap_or(0)
                ),
            ));
        }
        if let Some(rtmd) = &mp4.rtmd_track {
            v_col = v_col.child(kv(
                "rtmd Track",
                format!("{} × {} B", rtmd.sample_count, rtmd.sample_size),
            ));
        }
        content = content.child(section_box("XAVC S Container", v_col));
    }

    content = content.child(section_box("Database Cross-Links", db_links));

    k.scroll_bar(
        col()
            .key("inspector-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .pl(10.0)
            .pr(12.0)
            .py(10.0)
            .child(content),
    )
}

fn render_histogram(hist: &RgbHistogram, dark: bool) -> El {
    // Downsample 256 bins -> 64 crisp vertical bars.
    let bar_count = 64usize;
    let bin_w = 256 / bar_count;
    let mut r_bars = [0u32; 64];
    let mut g_bars = [0u32; 64];
    let mut b_bars = [0u32; 64];
    let mut peak = 1u32;
    for i in 0..bar_count {
        let s = i * bin_w;
        let rs: u32 = hist.r[s..s + bin_w].iter().sum();
        let gs: u32 = hist.g[s..s + bin_w].iter().sum();
        let bs: u32 = hist.b[s..s + bin_w].iter().sum();
        r_bars[i] = rs;
        g_bars[i] = gs;
        b_bars[i] = bs;
        peak = peak.max(rs).max(gs).max(bs);
    }

    let h = 56.0f32;
    let col_r = rune::hex("#ef4444").unwrap_or(Color::WHITE).alpha(0.65);
    let col_g = rune::hex("#22c55e").unwrap_or(Color::WHITE).alpha(0.55);
    let col_b = rune::hex("#3b82f6").unwrap_or(Color::WHITE).alpha(0.60);

    let mut strip = row()
        .w_full()
        .h(h)
        .radius(4.0)
        .fill(theme::subtle_surface(dark))
        .items_end()
        .gap(1.0)
        .px(2.0)
        .py(2.0);
    for i in 0..bar_count {
        let rh = ((r_bars[i] as f32 / peak as f32) * (h - 4.0)).max(1.0);
        let gh = ((g_bars[i] as f32 / peak as f32) * (h - 4.0)).max(1.0);
        let bh = ((b_bars[i] as f32 / peak as f32) * (h - 4.0)).max(1.0);
        let max_h = rh.max(gh).max(bh);
        let color = if r_bars[i] >= g_bars[i] && r_bars[i] >= b_bars[i] {
            col_r
        } else if g_bars[i] >= b_bars[i] {
            col_g
        } else {
            col_b
        };
        strip = strip.child(
            el().grow(1.0)
                .h(max_h)
                .radius(1.0)
                .fill(color),
        );
    }
    strip
}
