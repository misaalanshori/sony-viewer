use rune::{Color, Drag, El, Phase, PlayerState, ScrollSpec, SurfaceFit, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sony_card::{MediaKind, format_duration_ms};

use crate::state::{AppState, DecodeMode, NavSection, transform_face_box};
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
                    .on_press(|st: &mut AppState| st.nav = NavSection::Gallery)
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
                .on_press(|st: &mut AppState| st.nav = NavSection::Gallery)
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
                .on_press(|st: &mut AppState| {
                    st.zoom = 1.0;
                    st.pan = (0.0, 0.0);
                })
                .build(k),
        )
        .child(
            Button::new("−")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.zoom = (st.zoom / 1.25).clamp(1.0, 4.0))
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
                .on_press(|st: &mut AppState| st.zoom = (st.zoom * 1.25).clamp(1.0, 4.0))
                .build(k),
        );

    let stage_inner = if let Some((px, iw, ih)) = preview_entry {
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

        // Compute exact fitted image box inside an 860x620 reference frame scaled by zoom.
        let max_w = 820.0f32;
        let max_h = 620.0f32;
        let aspect = (*iw as f32 / (*ih as f32).max(1.0)).max(0.1);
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

        // Center container holding the image (plus drag-to-pan when zoomed).
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .clip_rounded(8.0)
            .fill(Color::BLACK)
            .on_drag(|st: &mut AppState, d: &mut Drag, _| {
                if st.zoom > 1.0 && matches!(d.phase, Phase::Move) {
                    st.pan.0 = (st.pan.0 + d.dx).clamp(-600.0, 600.0);
                    st.pan.1 = (st.pan.1 + d.dy).clamp(-600.0, 600.0);
                }
            })
            .child(el().size(disp_w, disp_h).child(img_box))
    } else if let Some(e) = err {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .fill(Color::BLACK)
            .radius(8.0)
            .child(
                text(format!("Decode error: {e}"))
                    .font(k.ty.body)
                    .color(theme::status_err(s.dark)),
            )
    } else {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(6.0)
            .fill(Color::BLACK)
            .radius(8.0)
            .child(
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

    let footer_hint = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            text(match s.decode_mode {
                DecodeMode::EmbeddedPreview => "Source: IFD0 Embedded JPEG Preview (1616×1080)",
                DecodeMode::Arw2Raw14Bit => {
                    "Source: Pure-Rust 14-bit ARW2 RAW Decompressor + Half-Size RGGB Demosaic"
                }
            })
            .font(k.ty.small)
            .color(k.c.text_weak),
        )
        .child(
            text("Keys: ←/→ navigate · R toggle RAW · F toggle faces")
                .font(k.ty.small)
                .color(k.c.text_weak),
        );

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(14.0)
        .py(12.0)
        .gap(8.0)
        .child(toolbar)
        .child(stage_inner)
        .child(footer_hint)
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
                .on_press(|st: &mut AppState| st.nav = NavSection::Gallery)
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
        .child(
            text(
                s.video_remuxed_note
                    .as_deref()
                    .unwrap_or("Native rune::Player"),
            )
            .font(k.ty.small)
            .color(if s.video_remuxed_note.is_some() {
                theme::status_warn(s.dark)
            } else {
                theme::status_ok(s.dark)
            })
            .truncate(),
        );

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
                let frac = (d.x / 760.0).clamp(0.0, 1.0) as f64;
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
