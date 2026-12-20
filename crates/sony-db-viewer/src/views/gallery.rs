use rune::{Color, El, GesturePhase, MagnifyEvent, ScrollSpec, SurfaceFit, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, TextInput};
use sony_card::{MediaKind, format_bytes, format_duration_ms};

use crate::state::{AppState, MediaFilter, NavSection};
use crate::theme;

pub fn view_gallery(s: &AppState, k: &Kit) -> El {
    let Some(card) = &s.card else {
        return col()
            .w_full()
            .h_full()
            .center()
            .child(
                text("Open a Sony memory card folder to browse media.")
                    .font(k.ty.body)
                    .color(k.c.text_weak),
            );
    };

    let indices = s.filtered_asset_indices();

    let filter_btn = |label: &str, f: MediaFilter| {
        let active = s.media_filter == f;
        Button::new(label)
            .control_size(ControlSize::Small)
            .variant(if active {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Ghost
            })
            .on_press(move |st: &mut AppState| st.media_filter = f)
            .build(k)
            .key(format!("flt-{f:?}"))
    };

    let filter_row = row()
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(6.0)
        .items_center()
        .fill(theme::card_surface(s.dark))
        .border(1.0, theme::card_border(s.dark))
        .radius(8.0)
        .child(
            el().w(180.0).child(
                TextInput::new(&s.search)
                    .placeholder("Search stem / lens…")
                    .on_edit(|st: &mut AppState| &mut st.search)
                    .build(k),
            ),
        )
        .child(filter_btn("All", MediaFilter::All))
        .child(filter_btn("Stills", MediaFilter::Stills))
        .child(filter_btn("Video", MediaFilter::Video))
        .child(filter_btn("Faces", MediaFilter::HasFaces))
        .child(filter_btn("JPG Del", MediaFilter::DeletedJpg))
        .child(el().grow(1.0))
        .child(
            Button::new("−")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.adjust_gallery_cols(1))
                .build(k)
                .key("btn-cols-more"),
        )
        .child(
            text(format!("{}×", s.gallery_cols.clamp(2, 6)))
                .font(k.ty.small)
                .color(k.c.text_weak),
        )
        .child(
            Button::new("+")
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.adjust_gallery_cols(-1))
                .build(k)
                .key("btn-cols-fewer"),
        )
        .child(
            Button::new(format!("Sort: {}", s.sort_order.label()))
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.sort_order = st.sort_order.next())
                .build(k)
                .key("btn-sort"),
        )
        .child(
            text(format!("{} / {}", indices.len(), card.assets.len()))
                .font(k.ty.small)
                .color(k.c.text_weak),
        );
    let filter_row = if !s.failed_thumbs.is_empty() {
        filter_row.child(
            Button::new(format!("Retry Thumbs ({})", s.failed_thumbs.len()))
                .control_size(ControlSize::Small)
                .variant(ButtonVariant::Ghost)
                .on_press(|st: &mut AppState| st.retry_failed_thumbs())
                .build(k)
                .key("btn-retry-thumbs"),
        )
    } else {
        filter_row
    };

    let lenses = s.known_lenses();
    let lens_bar = if !lenses.is_empty() {
        let mut lr = row().w_full().gap(6.0).items_center();
        lr = lr.child(text("Lens:").font(k.ty.small).color(k.c.text_weak));
        lr = lr.child(
            Button::new("Any")
                .control_size(ControlSize::Small)
                .variant(if s.lens_filter.is_none() {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Ghost
                })
                .on_press(|st: &mut AppState| st.lens_filter = None)
                .build(k),
        );
        for lens in lenses {
            let active = s.lens_filter.as_deref() == Some(lens.as_str());
            let l_clone = lens.clone();
            lr = lr.child(
                Button::new(lens)
                    .control_size(ControlSize::Small)
                    .variant(if active {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_press(move |st: &mut AppState| st.lens_filter = Some(l_clone.clone()))
                    .build(k),
            );
        }
        Some(lr)
    } else {
        None
    };

    // Responsive column grid controlled by pinch-to-zoom or toolbar −/+ controls.
    let cols = s.gallery_cols.clamp(2, 6);
    let thumb_h = match cols {
        2 => 190.0,
        3 => 150.0,
        4 => 120.0,
        5 => 100.0,
        _ => 86.0,
    };
    let mut grid = col().w_full().gap(10.0).pr(10.0);
    for (ri, chunk) in indices.chunks(cols).enumerate() {
        let mut r = row().key(format!("grid-row-{ri}")).w_full().gap(10.0);
        for &idx in chunk {
            let asset = &card.assets[idx];
            let selected = s.selected_asset_idx == Some(idx);
            let is_video = matches!(asset.kind, MediaKind::VideoMp4 | MediaKind::VideoMts);

            let thumb_well = if let Some(px) = s.thumbs.get(&asset.id) {
                el().w_full()
                    .h(thumb_h)
                    .radius(6.0)
                    .fill(Color::BLACK)
                    .clip_rounded(6.0)
                    .pixels_fit(px, SurfaceFit::Fit)
            } else {
                el().w_full()
                    .h(thumb_h)
                    .radius(6.0)
                    .center()
                    .fill(theme::subtle_surface(s.dark))
                    .child(
                        text(if s.pending_thumbs.contains(&asset.id) {
                            "Decoding…"
                        } else if is_video {
                            "MP4"
                        } else {
                            "ARW"
                        })
                        .font(k.ty.small)
                        .color(k.c.text_weak),
                    )
            };

            let mut badges = row().gap(4.0).items_center();
            let badge = |txt: &str, c: Color| {
                el().px(5.0)
                    .py(1.0)
                    .radius(3.0)
                    .fill(theme::subtle_surface(s.dark))
                    .child(text(txt).font(k.ty.small_medium).color(c))
            };
            if is_video {
                badges = badges.child(badge("XAVC S", theme::status_info(s.dark)));
                badges = badges.child(badge(
                    &format_duration_ms(asset.duration_ms),
                    k.c.text_strong,
                ));
            } else {
                badges = badges.child(badge("ARW", theme::status_ok(s.dark)));
                if asset.has_deleted_jpg() {
                    badges = badges.child(badge("JPG×", theme::status_warn(s.dark)));
                }
            }
            if asset.has_faces() {
                badges = badges.child(badge(
                    &format!("F:{}", asset.faces.len()),
                    theme::accent_orange(s.dark),
                ));
            }

            let meta_line = if let Some(m) = s.arw_metas.get(&asset.id) {
                format!(
                    "{} · {} · ISO {}",
                    m.exposure_time,
                    m.f_number,
                    m.iso.map(|v| v.to_string()).unwrap_or_else(|| "—".into())
                )
            } else {
                format_bytes(asset.display_size())
            };

            let border_color = if selected {
                theme::accent_orange(s.dark)
            } else {
                theme::card_border(s.dark)
            };
            let card_el = col()
                .key(format!("card-{idx}"))
                .grow(1.0)
                .min_w(0.0)
                .px(8.0)
                .py(8.0)
                .gap(6.0)
                .radius(8.0)
                .fill(theme::card_surface(s.dark))
                .border(if selected { 1.5 } else { 1.0 }, border_color)
                .on_press(move |st: &mut AppState| {
                    if st.selected_asset_idx == Some(idx) {
                        st.set_nav(NavSection::Viewer);
                    } else {
                        st.selected_asset_idx = Some(idx);
                    }
                })
                .on_double_press(move |st: &mut AppState| {
                    st.selected_asset_idx = Some(idx);
                    st.set_nav(NavSection::Viewer);
                })
                .child(thumb_well)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            text(&asset.stem)
                                .font(k.ty.small_medium)
                                .color(k.c.text_strong)
                                .truncate(),
                        )
                        .child(
                            text(
                                asset
                                    .display_index
                                    .map(|d| format!("#{d}"))
                                    .unwrap_or_default(),
                            )
                            .font(k.ty.small)
                            .color(k.c.text_weak),
                        ),
                )
                .child(badges)
                .child(
                    text(meta_line)
                        .font(k.ty.small)
                        .color(k.c.text_weak)
                        .truncate(),
                );
            r = r.child(card_el);
        }
        // Pad incomplete final row so cards keep uniform column widths.
        for _ in chunk.len()..cols {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }

    if indices.is_empty() {
        grid = grid.child(
            el().w_full()
                .py(40.0)
                .center()
                .child(
                    text("No media matches the current filter.")
                        .font(k.ty.body)
                        .color(k.c.text_weak),
                ),
        );
    }

    let mut top = col().w_full().gap(8.0).child(filter_row);
    if let Some(lb) = lens_bar {
        top = top.child(lb);
    }

    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .child(top)
        .child(
            k.scroll_bar(
                col()
                    .key("gallery-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .on_magnify(|st: &mut AppState, ev: MagnifyEvent, _| {
                        match ev.phase {
                            GesturePhase::Began | GesturePhase::Ended => {
                                st.gallery_pinch_accum = 0.0;
                            }
                            GesturePhase::Moved => {
                                st.apply_gallery_pinch(ev.delta);
                            }
                        }
                        true
                    })
                    .child(grid),
            ),
        )
}
