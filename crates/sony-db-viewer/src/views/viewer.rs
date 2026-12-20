use rune::{
    Color, Drag, El, GesturePhase, MagnifyEvent, Phase, PlayerState, ScrollSpec, SurfaceFit,
    WheelEvent, col, el, row, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::{MediaKind, RawDevelopOptions, WbPresetChoice, format_duration_ms};

use crate::state::{AppState, DecodeMode, NavSection, VideoRemuxState, transform_face_box};
use crate::theme;

pub fn view_viewer(s: &AppState, k: &Kit) -> El {
    let Some(asset) = s.selected_asset() else {
        return col()
            .w_full()
            .h_full()
            .center()
            .gap(8.0)
            .child(
                text("Select a photo or video from the Media Gallery.")
                    .font(k.ty.body)
                    .color(k.c.text_weak),
            )
            .child(
                Button::new("Back to Gallery")
                    .control_size(ControlSize::Small)
                    .variant(ButtonVariant::Contrast)
                    .on_press(|st: &mut AppState| st.set_nav(NavSection::Gallery))
                    .build(k),
            );
    };

    if matches!(asset.kind, MediaKind::VideoMp4 | MediaKind::VideoMts) {
        view_video_player(s, asset, k)
    } else {
        view_photo_lightbox(s, asset, k)
    }
}

fn view_photo_lightbox(s: &AppState, asset: &sony_card::MediaAsset, k: &Kit) -> El {
    let key = s.preview_cache_key(&asset.id);
    let preview_entry = s.previews.get(&key);
    let is_loading = s.pending_previews.contains(&key);
    let err = s.preview_errors.get(&key);

    let toolbar = row()
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(6.0)
        .items_center()
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .radius(8.0)
        .child(
            Button::new("← Gallery")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.set_nav(NavSection::Gallery))
                .build(k),
        )
        .child(
            Button::new("Prev")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.step_selected_asset(-1))
                .build(k),
        )
        .child(
            Button::new("Next")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.step_selected_asset(1))
                .build(k),
        )
        .child(
            text(format!(
                "{}  {}",
                asset.stem,
                asset
                    .display_index
                    .map(|d| format!("#{d}"))
                    .unwrap_or_default()
            ))
            .font(k.ty.body_medium)
            .color(k.c.text_strong),
        )
        .child(el().grow(1.0))
        .child(
            Button::new(if s.decode_mode == DecodeMode::EmbeddedPreview {
                "Preview JPEG"
            } else {
                "14-bit ARW2 RAW"
            })
            .control_size(ControlSize::Small)
            .variant(if s.decode_mode == DecodeMode::Arw2Raw14Bit {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Ghost
            })
            .on_press(|st: &mut AppState| {
                st.decode_mode = match st.decode_mode {
                    DecodeMode::EmbeddedPreview => DecodeMode::Arw2Raw14Bit,
                    DecodeMode::Arw2Raw14Bit => DecodeMode::EmbeddedPreview,
                };
            })
            .build(k)
            .key("btn-decode-mode"),
        )
        .child(
            Button::new(format!(
                "Faces ({}) {}",
                asset.faces.len(),
                if s.show_faces { "ON" } else { "OFF" }
            ))
            .control_size(ControlSize::Small)
            .variant(if s.show_faces && asset.has_faces() {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Ghost
            })
            .on_press(|st: &mut AppState| st.show_faces = !st.show_faces)
            .build(k)
            .key("btn-faces"),
        )
        .child(
            Button::new("Fit")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.lightbox_reset_view())
                .build(k),
        )
        .child(
            Button::new("−")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.lightbox_zoom_by(1.0 / 1.25, None))
                .build(k),
        )
        .child(
            text(format!("{:.0}%", s.zoom * 100.0))
                .font(k.ty.small)
                .color(k.c.text_weak),
        )
        .child(
            Button::new("+")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.lightbox_zoom_by(1.25, None))
                .build(k),
        );

    let stage_content = if let Some(entry) = preview_entry {
        let (px, iw, ih) = (&entry.pixels, entry.width, entry.height);
        let orient = s
            .arw_metas
            .get(&asset.id)
            .map(|m| m.orientation)
            .unwrap_or(1);
        let (sensor_w, sensor_h) = s
            .arw_metas
            .get(&asset.id)
            .map(|m| (m.crop_size.0 as f32, m.crop_size.1 as f32))
            .unwrap_or((6000.0, 4000.0));

        // Fit image responsively inside the measured lightbox stage, scaled by zoom.
        let (stage_w, stage_h) = s.lightbox_stage_size;
        let max_w = if stage_w >= 100.0 {
            (stage_w - 24.0).max(100.0)
        } else {
            820.0
        };
        let max_h = if stage_h >= 100.0 {
            (stage_h - 24.0).max(100.0)
        } else {
            620.0
        };
        let aspect = (iw as f32 / (ih as f32).max(1.0)).max(0.1);
        let (base_w, base_h) = if max_w / max_h > aspect {
            (max_h * aspect, max_h)
        } else {
            (max_w, max_w / aspect)
        };
        let disp_w = base_w * s.zoom;
        let disp_h = base_h * s.zoom;

        let mut img_box = el()
            .key("lightbox-image")
            .size(disp_w, disp_h)
            .absolute(s.pan.0, s.pan.1)
            .radius(4.0)
            .pixels_fit(px, SurfaceFit::Fill);

        if s.show_faces && !asset.faces.is_empty() {
            let orange = theme::accent_orange(s.dark);
            for (fi, f) in asset.faces.iter().enumerate() {
                let nb = transform_face_box(
                    f.x,
                    f.y,
                    f.width,
                    f.height,
                    sensor_w,
                    sensor_h,
                    orient,
                    format!("#{}", fi + 1),
                );
                let bx = nb.x * disp_w;
                let by = nb.y * disp_h;
                let bw = (nb.w * disp_w).max(12.0);
                let bh = (nb.h * disp_h).max(12.0);
                img_box = img_box.child(
                    el().key(format!("face-box-{fi}"))
                        .size(bw, bh)
                        .absolute(bx, by)
                        .radius(3.0)
                        .border(2.0, orange)
                        .child(
                            el().px(4.0)
                                .py(1.0)
                                .absolute(0.0, -15.0)
                                .radius(3.0)
                                .fill(orange)
                                .child(
                                    text(&nb.label)
                                        .font(k.ty.small_medium)
                                        .color(Color::WHITE),
                                ),
                        ),
                );
            }
        }

        el().size(disp_w, disp_h).child(img_box)
    } else if let Some(e) = err {
        col()
            .center()
            .gap(10.0)
            .child(
                text(format!("Decode error: {e}"))
                    .font(k.ty.body)
                    .color(theme::status_err(s.dark)),
            )
            .child(
                Button::new("Retry Decode")
                    .control_size(ControlSize::Small)
                    .variant(ButtonVariant::Contrast)
                    .on_press(|st: &mut AppState| st.retry_selected_preview())
                    .build(k)
                    .key("btn-retry-preview"),
            )
    } else {
        col().center().gap(6.0).child(
            text(if is_loading {
                match s.decode_mode {
                    DecodeMode::EmbeddedPreview => "Decoding 1616×1080 embedded JPEG preview…",
                    DecodeMode::Arw2Raw14Bit => {
                        "Decompressing & demosaicing 14-bit Sony ARW2 RAW…"
                    }
                }
            } else {
                "Preparing preview…"
            })
            .font(k.ty.body)
            .color(k.c.text_weak),
        )
    };

    // Always attach gesture handlers to the stage (even while decoding/loading the next photo).
    let stage_inner = row()
        .key("lightbox-stage")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .clip_rounded(8.0)
        .fill(Color::BLACK)
        .on_layout_tx(|st: &mut AppState, r: [f32; 4], tx| {
            let (w, h) = (r[2], r[3]);
            if w >= 100.0
                && h >= 100.0
                && ((w - st.lightbox_stage_size.0).abs() > 1.0
                    || (h - st.lightbox_stage_size.1).abs() > 1.0)
            {
                st.lightbox_stage_size = (w, h);
            } else {
                tx.live_only();
            }
        })
        .on_magnify(|st: &mut AppState, ev: MagnifyEvent, _| {
            if ev.delta.is_finite() && ev.delta != 0.0 {
                let factor = (1.0 + ev.delta).clamp(0.5, 2.0);
                st.lightbox_zoom_by(factor, Some((ev.x, ev.y)));
            }
            true
        })
        .on_smart_magnify(|st: &mut AppState, x: f32, y: f32, _| {
            st.lightbox_toggle_double_tap_zoom(Some((x, y)));
            true
        })
        .on_double_press(|st: &mut AppState| {
            st.lightbox_toggle_double_tap_zoom(None);
        })
        .on_wheel(|st: &mut AppState, ev: WheelEvent, _| {
            if st.zoom > 1.0 {
                st.lightbox_pan_by(ev.dx, ev.dy);
                return true;
            }
            match ev.phase {
                GesturePhase::Began => {
                    st.lightbox_swipe_accum = 0.0;
                    st.lightbox_swipe_triggered = false;
                }
                GesturePhase::Ended => {
                    st.lightbox_swipe_accum = 0.0;
                    st.lightbox_swipe_triggered = false;
                }
                GesturePhase::Moved => {}
            }
            if !ev.momentum
                && !st.lightbox_swipe_triggered
                && ev.dx.is_finite()
                && ev.dx.abs() > ev.dy.abs() * 1.25
            {
                st.lightbox_swipe_accum += ev.dx;
                if st.lightbox_swipe_accum <= -70.0 {
                    st.step_selected_asset(1);
                    st.lightbox_swipe_triggered = true;
                    st.lightbox_swipe_accum = 0.0;
                } else if st.lightbox_swipe_accum >= 70.0 {
                    st.step_selected_asset(-1);
                    st.lightbox_swipe_triggered = true;
                    st.lightbox_swipe_accum = 0.0;
                }
            }
            true
        })
        .on_drag(|st: &mut AppState, d: &mut Drag, _| {
            match d.phase {
                Phase::Down => {
                    if st.zoom > 1.0 {
                        st.lightbox_dragging_pan = true;
                        d.set_data_xy([st.pan.0, st.pan.1]);
                    } else {
                        st.lightbox_dragging_pan = false;
                    }
                }
                Phase::Move => {
                    if st.lightbox_dragging_pan && st.zoom > 1.0 {
                        let start = d.data_xy();
                        st.lightbox_set_pan(start[0] + d.dx, start[1] + d.dy);
                    }
                }
                Phase::Up => {
                    let was_panning = st.lightbox_dragging_pan;
                    st.lightbox_dragging_pan = false;
                    if was_panning && st.zoom > 1.0 {
                        let start = d.data_xy();
                        if d.escaped() {
                            st.lightbox_set_pan(start[0], start[1]);
                        } else if !d.cancelled() {
                            st.lightbox_set_pan(start[0] + d.dx, start[1] + d.dy);
                        }
                    } else if !was_panning
                        && st.zoom <= 1.0
                        && d.touch()
                        && !d.cancelled()
                        && d.dx.abs() > 55.0
                        && d.dx.abs() > d.dy.abs() * 1.3
                    {
                        st.step_selected_asset(if d.dx < 0.0 { 1 } else { -1 });
                    }
                }
            }
        })
        .child(stage_content);

    let raw_profile_bar = if s.decode_mode == DecodeMode::Arw2Raw14Bit {
        let info_txt = s
            .arw_metas
            .get(&asset.id)
            .map(|m| {
                let p = &m.raw_profile;
                let mut parts = Vec::new();
                if p.color_matrix.is_some() {
                    parts.push("0x7800 Matrix".to_string());
                }
                if let Some(lut) = &p.tone_lut {
                    parts.push(format!("{}-pt DRO LUT", lut.input.len()));
                }
                if !p.lens_profile.is_empty() {
                    parts.push("0x7032/35/37 Lens".to_string());
                }
                if parts.is_empty() {
                    "No SR2 profile tags".into()
                } else {
                    parts.join(" · ")
                }
            })
            .unwrap_or_else(|| "Loading SR2 tags…".into());
        Some(
            row()
                .w_full()
                .px(12.0)
                .py(6.0)
                .gap(6.0)
                .items_center()
                .fill(theme::subtle_surface(s.dark))
                .border(1.0, theme::card_border(s.dark))
                .radius(6.0)
                .child(
                    text("ARW Profile:")
                        .font(k.ty.small_medium)
                        .color(k.c.text_weak),
                )
                .child(
                    Button::new(if s.raw_opts.apply_sony_color_profile {
                        "Color: Sony"
                    } else {
                        "Color: Raw"
                    })
                    .control_size(ControlSize::Small)
                    .variant(if s.raw_opts.apply_sony_color_profile {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_press(|st: &mut AppState| {
                        st.raw_opts.apply_sony_color_profile =
                            !st.raw_opts.apply_sony_color_profile;
                    })
                    .build(k)
                    .key("btn-raw-color"),
                )
                .child(
                    Button::new(if s.raw_opts.apply_lens_profile {
                        "Lens: ON"
                    } else {
                        "Lens: OFF"
                    })
                    .control_size(ControlSize::Small)
                    .variant(if s.raw_opts.apply_lens_profile {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_press(|st: &mut AppState| {
                        st.raw_opts.apply_lens_profile = !st.raw_opts.apply_lens_profile;
                    })
                    .build(k)
                    .key("btn-raw-lens"),
                )
                .child(
                    Button::new(format!("WB: {}", s.raw_opts.wb_preset.label()))
                        .control_size(ControlSize::Small)
                        .variant(if s.raw_opts.wb_preset != WbPresetChoice::AsShot {
                            ButtonVariant::Contrast
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_press(|st: &mut AppState| {
                            st.raw_opts.wb_preset = st.raw_opts.wb_preset.next();
                        })
                        .build(k)
                        .key("btn-raw-wb"),
                )
                .child(
                    Button::new("Reset")
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_press(|st: &mut AppState| {
                            st.raw_opts = RawDevelopOptions::default();
                        })
                        .build(k)
                        .key("btn-raw-reset"),
                )
                .child(el().grow(1.0))
                .child(
                    text(info_txt)
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .truncate(),
                ),
        )
    } else {
        None
    };

    let footer_hint = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            text(match s.decode_mode {
                DecodeMode::EmbeddedPreview => "Source: IFD0 Embedded JPEG Preview (1616×1080)",
                DecodeMode::Arw2Raw14Bit => {
                    "Source: 14-bit ARW2 RAW + SR2 Color/DRO & Lens Profiles"
                }
            })
            .font(k.ty.small)
            .color(k.c.text_weak),
        )
        .child(
            text(if s.decode_mode == DecodeMode::Arw2Raw14Bit {
                "Pinch/Ctrl+wheel zoom · Swipe/←→ nav · R RAW · C color · L lens · W WB · F faces"
            } else {
                "Pinch / Ctrl+wheel zoom · Double-tap fit · Swipe or ←/→ navigate · R RAW · F faces"
            })
            .font(k.ty.small)
            .color(k.c.text_weak),
        );

    let mut root = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(14.0)
        .py(12.0)
        .gap(8.0)
        .child(toolbar);
    if let Some(bar) = raw_profile_bar {
        root = root.child(bar);
    }
    root.child(stage_inner).child(footer_hint)
}

fn view_video_player(s: &AppState, asset: &sony_card::MediaAsset, k: &Kit) -> El {
    let toolbar = row()
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(6.0)
        .items_center()
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .radius(8.0)
        .child(
            Button::new("← Gallery")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.set_nav(NavSection::Gallery))
                .build(k),
        )
        .child(
            text(format!(
                "{}  ·  XAVC S  ·  {}",
                asset.stem,
                format_duration_ms(asset.duration_ms)
            ))
            .font(k.ty.body_medium)
            .color(k.c.text_strong),
        )
        .child(el().grow(1.0))
        .child(match &s.video_remux_state {
            VideoRemuxState::Idle => text("Native rune::Player")
                .font(k.ty.small)
                .color(theme::status_ok(s.dark))
                .truncate(),
            VideoRemuxState::Remuxing { .. } => {
                text("Remuxing XAVC S LPCM audio → AAC for Windows playback…")
                    .font(k.ty.small)
                    .color(theme::status_warn(s.dark))
                    .truncate()
            }
            VideoRemuxState::Remuxed { note } => text(note)
                .font(k.ty.small)
                .color(theme::status_ok(s.dark))
                .truncate(),
            VideoRemuxState::Failed { error } => row()
                .gap(6.0)
                .items_center()
                .child(
                    text(format!("Remux failed: {error}"))
                        .font(k.ty.small)
                        .color(theme::status_err(s.dark))
                        .truncate(),
                )
                .child(
                    Button::new("Retry Remux")
                        .control_size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_press(|st: &mut AppState| st.retry_video_remux())
                        .build(k)
                        .key("btn-retry-remux"),
                ),
        });

    let (state_label, cur_time, dur, is_playing, is_muted, is_loop) = match &s.video_player {
        Some(p) => {
            let lbl = match p.state() {
                PlayerState::Loading => "Loading…".into(),
                PlayerState::Playing => "Playing".into(),
                PlayerState::Ready => "Paused".into(),
                PlayerState::Ended => "Ended".into(),
                PlayerState::Failed(e) => format!("Failed: {e}"),
                _ => "Idle".into(),
            };
            (
                lbl,
                p.time(),
                p.duration().unwrap_or(asset.duration_ms as f64 / 1000.0),
                p.is_playing(),
                p.muted(),
                p.looping(),
            )
        }
        None => (
            "Initializing…".into(),
            0.0,
            asset.duration_ms as f64 / 1000.0,
            false,
            true,
            true,
        ),
    };

    let video_surface = if let Some(p) = &s.video_player {
        el().key("video-surface")
            .w_full()
            .h(420.0)
            .radius(8.0)
            .fill(Color::BLACK)
            .clip_rounded(8.0)
            .video(p, SurfaceFit::Fit)
    } else if let Some(px) = s.thumbs.get(&asset.id) {
        el().w_full()
            .h(420.0)
            .radius(8.0)
            .fill(Color::BLACK)
            .clip_rounded(8.0)
            .pixels_fit(px, SurfaceFit::Fit)
    } else {
        el().w_full()
            .h(420.0)
            .radius(8.0)
            .center()
            .fill(Color::BLACK)
            .child(
                text("Opening XAVC S video…")
                    .font(k.ty.body)
                    .color(k.c.text_weak),
            )
    };

    // Scrub bar
    let pct = if dur > 0.0 {
        (cur_time / dur).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let scrub_bar = el()
        .key("video-scrub")
        .w_full()
        .h(14.0)
        .radius(7.0)
        .fill(theme::subtle_surface(s.dark))
        .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
            if let Some(p) = &st.video_player
                && let Some(d_s) = p.duration().filter(|x| *x > 0.0)
            {
                let frac = (d.x / d.w.max(1.0)).clamp(0.0, 1.0) as f64;
                p.seek(frac * d_s);
            }
        })
        .child(
            el().w_frac(pct.max(0.005))
                .h(14.0)
                .radius(7.0)
                .fill(theme::accent_orange(s.dark)),
        );

    let controls = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            Button::new(if is_playing { "Pause" } else { "Play" })
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Contrast)
                .on_press(|st: &mut AppState| {
                    if let Some(p) = &st.video_player {
                        if p.is_playing() {
                            p.pause();
                        } else {
                            p.play();
                        }
                    }
                })
                .build(k),
        )
        .child(
            Button::new("-1f")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| {
                    if let Some(p) = &st.video_player {
                        p.step(-1);
                    }
                })
                .build(k),
        )
        .child(
            Button::new("+1f")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| {
                    if let Some(p) = &st.video_player {
                        p.step(1);
                    }
                })
                .build(k),
        )
        .child(
            Button::new(if is_muted { "Unmute" } else { "Mute" })
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| {
                    if let Some(p) = &st.video_player {
                        p.set_muted(!p.muted());
                    }
                })
                .build(k),
        )
        .child(
            Button::new(if is_loop { "Loop ON" } else { "Loop OFF" })
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| {
                    if let Some(p) = &st.video_player {
                        p.set_looping(!p.looping());
                    }
                })
                .build(k),
        )
        .child(el().grow(1.0))
        .child(
            text(format!("{state_label}  ·  {cur_time:.2} / {dur:.2} s"))
                .font(k.ty.mono)
                .color(k.c.text_strong),
        );

    // Keyframe filmstrip
    let filmstrip_el = s.video_filmstrip.as_ref().map(|strip| {
        let mut r = row()
            .w_full()
            .h(48.0)
            .radius(6.0)
            .clip_rounded(6.0)
            .gap(2.0);
        for frame in strip.frames() {
            let t_seek = frame.requested_time();
            let tile = el()
                .grow(1.0)
                .h(48.0)
                .on_press(move |st: &mut AppState| {
                    if let Some(p) = &st.video_player {
                        p.seek(t_seek);
                    }
                });
            r = r.child(if frame.is_ready() {
                tile.pixels_fit(frame.pixels(), SurfaceFit::Fill)
            } else {
                tile.fill(theme::subtle_surface(s.dark))
            });
        }
        r
    });

    // Synchronized rtmd KLV + 0x0032 face timeline
    let mut rtmd_box = col()
        .grow(1.0)
        .min_w(0.0)
        .px(10.0)
        .py(10.0)
        .gap(4.0)
        .radius(6.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text("Synchronized rtmd KLV Metadata")
                .font(k.ty.small_medium)
                .color(theme::accent_orange(s.dark)),
        );
    if let Some(rs) = &s.video_rtmd_sample {
        rtmd_box = rtmd_box.child(
            text(format!(
                "Frame #{} @ 0x{:x} ({} packets)",
                rs.frame_index,
                rs.file_offset,
                rs.packets.len()
            ))
            .font(k.ty.small)
            .color(k.c.text_weak),
        );
        for pkt in rs.packets.iter().take(4) {
            rtmd_box = rtmd_box.child(
                text(format!("UL {} ({} items)", &pkt.key_hex[..16], pkt.items.len()))
                    .font(k.ty.mono)
                    .color(k.c.text_strong),
            );
        }
    } else {
        rtmd_box = rtmd_box.child(
            text("Scrub or play to inspect per-frame SMPTE KLV packets.")
                .font(k.ty.small)
                .color(k.c.text_weak),
        );
    }

    let mut face_timeline = col()
        .grow(1.0)
        .min_w(0.0)
        .px(10.0)
        .py(10.0)
        .gap(4.0)
        .radius(6.0)
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .child(
            text(format!(
                "0x0032 Face Timeline ({} samples — click to seek)",
                asset.faces.len()
            ))
            .font(k.ty.small_medium)
            .color(theme::accent_orange(s.dark)),
        );
    let ts_scale = asset.face_timescale.max(1) as f64;
    for (fi, f) in asset.faces.iter().step_by(8).take(6).enumerate() {
        let sec = f.pts as f64 / ts_scale;
        face_timeline = face_timeline.child(
            Button::new(format!(
                "#{fi}  {sec:.2}s  ({},{}) {}×{}",
                f.x, f.y, f.width, f.height
            ))
            .control_size(ControlSize::Small)
            .variant(ButtonVariant::Ghost)
            .on_press(move |st: &mut AppState| {
                if let Some(p) = &st.video_player {
                    p.seek(sec);
                }
            })
            .build(k),
        );
    }

    let mut body = col()
        .key("viewer-video-scroll")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .px(14.0)
        .py(12.0)
        .gap(8.0)
        .child(toolbar)
        .child(video_surface)
        .child(scrub_bar)
        .child(controls);
    if let Some(fs) = filmstrip_el {
        body = body.child(fs);
    }
    k.scroll_bar(body.child(row().w_full().gap(10.0).child(rtmd_box).child(face_timeline)))
}
