use rune::{Cx, Drag, El, Icon, Phase, SwipeEdge, col, row, text};
use rune_kit::shell::{Sidebar, SidebarRow, SidebarSection, SplitView, Toolbar};
use rune_kit::{Button, ButtonVariant, ControlSize};

use crate::state::{AppState, NavSection};
use crate::theme;

pub mod db_avchd;
pub mod db_inp;
pub mod db_int;
pub mod db_m4root;
pub mod db_prv;
pub mod gallery;
pub mod home;
pub mod inspector;
pub mod overview;
pub mod viewer;

static ICON_HOME: Icon = Icon {
    name: "sony-home",
    view: 16.0,
    body: r#"<path d="M2.5 7.2L8 2.5L13.5 7.2V13.2C13.5 13.5 13.2 13.8 12.9 13.8H9.7V9.8H6.3V13.8H3.1C2.8 13.8 2.5 13.5 2.5 13.2V7.2Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#,
};

static ICON_OVERVIEW: Icon = Icon {
    name: "sony-overview",
    view: 16.0,
    body: r#"<rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.2" fill="none"/><rect x="9" y="2.5" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.2" fill="none"/><rect x="2.5" y="9" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.2" fill="none"/><rect x="9" y="9" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.2" fill="none"/>"#,
};
static ICON_GALLERY: Icon = Icon {
    name: "sony-gallery",
    view: 16.0,
    body: r#"<rect x="2" y="3" width="12" height="10" rx="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><circle cx="5.5" cy="6.2" r="1.1" fill="currentColor"/><path d="M3 11.5L6.2 8.4L8.8 10.6L11 8.6L13 11" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_DB: Icon = Icon {
    name: "sony-db",
    view: 16.0,
    body: r#"<ellipse cx="8" cy="4" rx="5.5" ry="2" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M2.5 4V12C2.5 13.1 4.96 14 8 14C11.04 14 13.5 13.1 13.5 12V4" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M2.5 8C2.5 9.1 4.96 10 8 10C11.04 10 13.5 9.1 13.5 8" stroke="currentColor" stroke-width="1.2" fill="none"/>"#,
};
static ICON_HEX: Icon = Icon {
    name: "sony-hex",
    view: 16.0,
    body: r#"<rect x="2.5" y="2.5" width="11" height="11" rx="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M5 6H11M5 8.5H9.5M5 11H8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
};

pub fn root_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let k = theme::sony_kit(s.dark);

    let status_bar = row()
        .w_full()
        .h(26.0)
        .px(12.0)
        .items_center()
        .justify_between()
        .fill(theme::subtle_surface(s.dark))
        .child(
            text(&s.status_line)
                .font(k.ty.small)
                .color(k.c.text_weak)
                .truncate(),
        )
        .child(
            text(if s.loading_card {
                "Loading…"
            } else {
                "Read-only mode"
            })
            .font(k.ty.small)
            .color(theme::status_ok(s.dark)),
        );

    let attach_drop = |el: El| {
        el.on_drop_files(|st: &mut AppState, paths: &[std::path::PathBuf], _| {
            if let Some(p) = paths.first() {
                let target = if p.is_dir() {
                    p.clone()
                } else {
                    p.parent().unwrap_or(p).to_path_buf()
                };
                st.load_card_sync_or_async(target, true);
            }
        })
    };

    if s.nav == NavSection::Home && s.card.is_none() {
        return attach_drop(
            col()
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(k.c.bg_base)
                .child(col().grow(1.0).min_h(0.0).w_full().child(home::view_home(s, &k)))
                .child(status_bar),
        );
    }

    let mut trailing = row().gap(6.0).items_center().child(
        Button::new("Open Card…")
            .variant(ButtonVariant::Contrast)
            .control_size(ControlSize::Small)
            .on_press(|_s: &mut AppState, tx: &mut rune::Tx| {
                let opts = rune::FileDialogOptions {
                    title: "Select Sony Memory Card Root Folder".into(),
                    ..Default::default()
                };
                tx.open_folder(opts, |st: &mut AppState, res, _| {
                    if let Ok(Some(folder)) = res {
                        st.load_card_sync_or_async(folder, true);
                    }
                });
            })
            .build(&k)
            .key("btn-open-card"),
    );
    if s.card.is_some() {
        trailing = trailing.child(
            Button::new("Close Card")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.close_card())
                .build(&k)
                .key("btn-close-card"),
        );
    }
    trailing = trailing
        .child(
            Button::new("Inspector")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.inspector.toggle())
                .build(&k)
                .key("btn-inspector"),
        )
        .child(
            Button::new(if s.dark { "Light" } else { "Dark" })
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.dark = !st.dark)
                .build(&k)
                .key("btn-theme"),
        );

    let toolbar = Toolbar::new()
        .title(format!("Sony Image DB Viewer — {}", s.nav.title()))
        .trailing(trailing);

    let nav_row = |label: &str, icon: &'static Icon, target: NavSection, count: Option<usize>| {
        let mut r = SidebarRow::new(label)
            .icon(icon)
            .height(30.0)
            .selected(s.nav == target)
            .on_select(move |st: &mut AppState, _| st.set_nav(target));
        if let Some(n) = count {
            r = r.detail(n.to_string());
        }
        r.build(&k).key(format!("nav-{target:?}"))
    };

    let (asset_n, inp_n, prv_n, int_n, m4_n, file_n) = match &s.card {
        Some(c) => (
            Some(c.assets.len()),
            c.avf_inp.as_ref().map(|d| d.records.len()),
            c.avf_prv.as_ref().map(|d| d.primary_entries.len()),
            c.avf_int.as_ref().map(|d| d.total_slots),
            c.m4root.as_ref().map(|d| d.clip_files.len()),
            Some(c.files.len()),
        ),
        None => (None, None, None, None, None, None),
    };

    let sidebar = Sidebar::new()
        .label("Card Navigation")
        .inset(0.0)
        .header_padding(8.0, 8.0)
        .section(
            SidebarSection::new("Start")
                .rows([nav_row("Main Menu", &ICON_HOME, NavSection::Home, None)]),
        )
        .section(
            SidebarSection::new("Media")
                .rows([
                    nav_row("Card Overview", &ICON_OVERVIEW, NavSection::Overview, None),
                    nav_row("Media Gallery", &ICON_GALLERY, NavSection::Gallery, asset_n),
                    nav_row("Lightbox / Player", &ICON_GALLERY, NavSection::Viewer, None),
                ]),
        )
        .section(
            SidebarSection::new("Sony Databases")
                .rows([
                    nav_row("AVIN0001.INP", &ICON_DB, NavSection::DbInp, inp_n),
                    nav_row("PRV00001.BIN", &ICON_DB, NavSection::DbPrv, prv_n),
                    nav_row("AVIN0001.INT", &ICON_DB, NavSection::DbInt, int_n),
                    nav_row("M4ROOT / MP4", &ICON_DB, NavSection::DbM4Root, m4_n),
                    nav_row("AVCHD / BDMV", &ICON_DB, NavSection::DbAvchd, None),
                ]),
        )
        .section(
            SidebarSection::new("Diagnostics")
                .rows([nav_row("Hex Inspector", &ICON_HEX, NavSection::HexViewer, file_n)]),
        )
        .build(&k);

    let main_content = match s.nav {
        NavSection::Home => home::view_home(s, &k),
        NavSection::Overview => overview::view_overview(s, &k),
        NavSection::Gallery => gallery::view_gallery(s, &k),
        NavSection::Viewer => viewer::view_viewer(s, &k),
        NavSection::DbInp => db_inp::view_db_inp(s, &k),
        NavSection::DbPrv => db_prv::view_db_prv(s, &k),
        NavSection::DbInt => db_int::view_db_int(s, &k),
        NavSection::DbM4Root => db_m4root::view_db_m4root(s, &k),
        NavSection::DbAvchd => db_avchd::view_db_avchd(s, &k),
        NavSection::HexViewer => overview::view_hex_inspector(s, &k),
    };

    let mut main_col = col().w_full().h_full().min_h(0.0);
    if let Some(err) = &s.error_banner
        && s.nav != NavSection::Home
    {
        main_col = main_col.child(
            row()
                .key("global-error-banner")
                .w_full()
                .px(12.0)
                .py(7.0)
                .gap(8.0)
                .items_center()
                .fill(theme::subtle_surface(s.dark))
                .border(1.0, theme::status_warn(s.dark))
                .child(
                    text("ERROR")
                        .font(k.ty.small_medium)
                        .color(theme::status_warn(s.dark)),
                )
                .child(
                    text(err)
                        .font(k.ty.small)
                        .color(k.c.text_strong)
                        .grow(1.0)
                        .wrap(),
                )
                .child(
                    Button::new("Dismiss")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| st.error_banner = None)
                        .build(&k)
                        .key("btn-dismiss-error"),
                ),
        );
    }
    main_col = main_col
        .child(col().grow(1.0).min_h(0.0).w_full().child(main_content))
        .child(status_bar);

    let inspector_content = inspector::view_inspector(s, &k);

    attach_drop(
        SplitView::new(main_col)
            .toolbar(toolbar)
            .sidebar(&s.sidebar, |st: &mut AppState| &mut st.sidebar, sidebar)
            .inspector(
                &s.inspector,
                |st: &mut AppState| &mut st.inspector,
                inspector_content,
            )
            .window_drag(true)
            .build(&k),
    )
    .on_edge_drag(SwipeEdge::Left, 24.0, |st: &mut AppState, d: &mut Drag, _| {
        if matches!(d.phase, Phase::Up) && !d.cancelled() && d.dx > 36.0 {
            st.sidebar.set_open(true);
        }
    })
    .on_edge_drag(SwipeEdge::Right, 24.0, |st: &mut AppState, d: &mut Drag, _| {
        if matches!(d.phase, Phase::Up) && !d.cancelled() && d.dx < -36.0 {
            st.inspector.set_open(true);
        }
    })
}
