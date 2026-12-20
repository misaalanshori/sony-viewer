#![forbid(unsafe_code)]

mod state;
mod theme;
mod views;

use rune::{App, AppSpec, Key, KeyEvent, Tx, Waker};
use state::{AppState, DecodeMode, NavSection, VideoRemuxState};
use std::path::PathBuf;
use std::time::Duration;

fn init() -> AppState {
    let args = rune::extra_args();
    let is_snap = args.iter().any(|a| a == "--snap")
        || std::env::args().any(|a| a == "--snap");
    let initial = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from);
    let mut s = AppState::new(initial);
    for a in args {
        if let Some(v) = a.strip_prefix("--view=") {
            s.nav = match v {
                "home" => NavSection::Home,
                "overview" => NavSection::Overview,
                "gallery" => NavSection::Gallery,
                "viewer" => NavSection::Viewer,
                "inp" => NavSection::DbInp,
                "prv" => NavSection::DbPrv,
                "int" => NavSection::DbInt,
                "m4root" => NavSection::DbM4Root,
                "avchd" => NavSection::DbAvchd,
                "hex" => NavSection::HexViewer,
                _ => s.nav,
            };
        } else if let Some(stem) = a.strip_prefix("--select=") {
            s.select_by_stem(stem);
        } else if a == "--raw" {
            s.decode_mode = DecodeMode::Arw2Raw14Bit;
        } else if a == "--no-color-profile" {
            s.raw_opts.apply_sony_color_profile = false;
        } else if a == "--no-lens-profile" {
            s.raw_opts.apply_lens_profile = false;
        }
    }
    if is_snap {
        if s.nav == NavSection::Home {
            s.scan_detected_cards_sync();
        }
        s.preload_thumbs_sync(12);
        if s.nav == NavSection::Viewer {
            s.preload_selected_preview_sync();
            if let Some(asset) = s.selected_asset().cloned()
                && matches!(asset.kind, sony_card::MediaKind::VideoMp4 | sony_card::MediaKind::VideoMts)
            {
                s.ensure_video_player(&asset);
            }
        }
    }
    s
}

fn setup(s: &mut AppState, waker: Waker) {
    s.waker = Some(waker);
    s.scan_detected_cards_async();
    if s.card.is_some() {
        s.request_missing_thumbs();
    }
}

fn poll(s: &mut AppState, _dt: f64, tx: &mut Tx) -> bool {
    let mut changed = s.drain_bg();
    if s.card.is_some() {
        s.request_missing_thumbs();
    }
    if s.nav == NavSection::Viewer {
        s.ensure_selected_preview();
        if s.poll_video_updates() {
            changed = true;
        }
    }
    if s.loading_card
        || s.scanning_drives
        || !s.pending_thumbs.is_empty()
        || !s.pending_previews.is_empty()
        || matches!(s.video_remux_state, VideoRemuxState::Remuxing { .. })
        || s.video_player.as_ref().is_some_and(|p| p.is_playing())
    {
        tx.wake_after(Duration::from_millis(50));
    }
    changed
}

fn on_key(s: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if s.nav != NavSection::Viewer {
        return false;
    }
    match &event.key {
        Key::Escape if s.zoom > 1.0 => s.lightbox_reset_view(),
        Key::Left => s.step_selected_asset(-1),
        Key::Right => s.step_selected_asset(1),
        Key::Text(t) if t.eq_ignore_ascii_case("r") => {
            s.decode_mode = match s.decode_mode {
                DecodeMode::EmbeddedPreview => DecodeMode::Arw2Raw14Bit,
                DecodeMode::Arw2Raw14Bit => DecodeMode::EmbeddedPreview,
            };
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("c") && s.decode_mode == DecodeMode::Arw2Raw14Bit => {
            s.raw_opts.apply_sony_color_profile = !s.raw_opts.apply_sony_color_profile;
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("l") && s.decode_mode == DecodeMode::Arw2Raw14Bit => {
            s.raw_opts.apply_lens_profile = !s.raw_opts.apply_lens_profile;
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("w") && s.decode_mode == DecodeMode::Arw2Raw14Bit => {
            s.raw_opts.wb_preset = s.raw_opts.wb_preset.next();
            s.ensure_selected_preview();
        }
        Key::Text(t) if t.eq_ignore_ascii_case("f") => s.show_faces = !s.show_faces,
        Key::Text(t) if t == " " => {
            if let Some(asset) = s.selected_asset()
                && matches!(asset.kind, sony_card::MediaKind::VideoMp4 | sony_card::MediaKind::VideoMts)
                && s.video_asset_id.as_deref() == Some(asset.id.as_str())
                && let Some(p) = &s.video_player
            {
                if p.is_playing() {
                    p.pause();
                } else {
                    p.play();
                }
            }
        }
        _ => return false,
    }
    true
}

fn main() {
    let spec = AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Sony Image DB Viewer", (1360.0, 860.0), init, views::root_view)
    };
    App::new(spec).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::MediaFilter;
    use rune::{Env, Runtime};

    fn real_card_path() -> Option<PathBuf> {
        if let Ok(env_dir) = std::env::var("SONY_CARD_TEST_DIR") {
            let p = PathBuf::from(env_dir);
            if p.join("AVF_INFO").exists() || p.join("DCIM").exists() {
                return Some(p);
            }
        }
        let d = std::path::Path::new(r"D:\");
        if d.join("AVF_INFO").exists() || d.join("DCIM").exists() {
            Some(d.to_path_buf())
        } else {
            None
        }
    }

    fn synthetic_arw_meta(orientation: u16) -> sony_card::arw::ArwMetadata {
        let mut maker_tags = Vec::new();
        for (k, v) in [
            ("ImageQuality", "6"),
            ("CreativeStyle", "Standard"),
            ("DynamicRangeOptimizer", "3"),
            ("ImageStabilization", "1"),
            ("ColorMode", "0"),
            ("ExposureMode", "7"),
            ("FlashLevel", "0"),
            ("WhiteBalance", "0"),
        ] {
            maker_tags.push((k.to_string(), v.to_string()));
        }
        sony_card::arw::ArwMetadata {
            make: "SONY".into(),
            model: "ILCE-6400".into(),
            software: "ILCE-6400 v2.00".into(),
            orientation,
            date_time: "2026:12:19 08:34:05".into(),
            date_time_original: "2026:12:19 08:34:05".into(),
            offset_time_original: "+07:00".into(),
            artist: "Test User".into(),
            copyright: "Test".into(),
            exposure_time: "1/250".into(),
            f_number: "f/3.5".into(),
            iso: Some(800),
            exposure_program: Some(3),
            exposure_bias: "-0.3 EV".into(),
            metering_mode: Some(5),
            flash: Some(0),
            focal_length: "16 mm".into(),
            focal_length_35mm: Some(24),
            lens_model: "E PZ 16-50mm F3.5-5.6 OSS".into(),
            white_balance_mode: Some(0),
            xmp_rating: Some(0),
            xmp_raw: None,
            raw_width: 6048,
            raw_height: 4024,
            crop_origin: (12, 12),
            crop_size: (6000, 4000),
            bits_per_sample: 14,
            compression: 32767,
            strip_offset: 659456,
            strip_byte_count: 24_337_152,
            tone_curve: [8000, 10400, 12900, 14100],
            black_level: [512, 512, 512, 512],
            white_level: 16383,
            wb_rggb_levels: [2956, 1024, 1024, 1972],
            cfa_pattern: [0, 1, 1, 2],
            preview_jpeg_offset: 0,
            preview_jpeg_len: 0,
            thumb_jpeg_offset: 0,
            thumb_jpeg_len: 0,
            maker_note: sony_card::arw::SonyMakerNote { tags: maker_tags },
            raw_profile: sony_card::SonyRawProfileData {
                color_matrix: Some([1280, -211, -12, 64, 1151, -159, 31, -259, 1284]),
                wb_presets: vec![
                    sony_card::WbPreset { name: "Daylight", rggb: [2624, 1024, 1024, 1884] },
                    sony_card::WbPreset { name: "Cloudy", rggb: [2828, 1024, 1024, 1724] },
                    sony_card::WbPreset { name: "Shade", rggb: [3112, 1024, 1024, 1548] },
                    sony_card::WbPreset { name: "Tungsten", rggb: [1632, 1024, 1024, 3456] },
                    sony_card::WbPreset { name: "Fluorescent", rggb: [2372, 1024, 1024, 2128] },
                    sony_card::WbPreset { name: "Flash", rggb: [3092, 1024, 1024, 1644] },
                ],
                tone_lut: Some(sony_card::SonyToneCurveLut {
                    input: (1..=16).map(|i| i * 2048).collect(),
                    output: (1..=16).map(|i| i * 16_000).collect(),
                }),
                lens_profile: sony_card::SonyLensProfile {
                    vignetting_knots: vec![0, 64, 256, 640, 1280, 2112, 3456, 5504, 8192, 11392, 15168],
                    ca_red_knots: vec![128, 0, 0, 0, 128, 256, 512, 896, 1152, 1536, 1920],
                    ca_blue_knots: vec![1280, 1408, 1408, 1408, 1280, 896, 512, 256, 0, -384, -1024],
                    distortion_knots: vec![79, -7, -129, -273, -453, -654, -891, -1136, -1402, -1660, -1933],
                },
                creative_style: Some("Standard".into()),
                dro_mode: Some(3),
            },
        }
    }

    fn synthetic_app_state() -> AppState {
        use sony_card::avchd::{AvchdDatabase, IndexBdm, IndexExtension};
        use sony_card::avf_inp::{
            AvfInpDatabase, AvfInpHeader, FaceDetectionEntry, InpRecord, InpRecordBody,
            MediaEntryRecord, RootDirEntry, ShadowDbRegion,
        };
        use sony_card::avf_int::IntThumbnails;
        use sony_card::avf_prv::{
            PrvCategorySummary, PrvHeader, PrvIndex, PrvItemKind, PrvLookupEntry, PrvPrimaryEntry,
        };
        use sony_card::m4root::{M4RootDatabase, MediaProfile};
        use sony_card::{
            CardFileEntry, HexSlice, IntegrityReport, MediaAsset, MediaKind, OnDiskStatus,
            SonyCard, SonyTimestamp, StorageBucket, Uuid16,
        };
        use std::collections::BTreeMap;

        let ts_raw = 1_700_000_000u32;
        let ts = SonyTimestamp {
            year: 2026,
            month: 12,
            day: 19,
            hour: 8,
            minute: 34,
            second: 5,
            tz_offset_min: Some(420),
        };
        let uuid = Uuid16([
            0x04, 0xc6, 0x5d, 0x1e, 0x76, 0x3e, 0x43, 0x64,
            0x80, 0x21, 0x38, 0xd6, 0x0b, 0x35, 0xbb, 0x52,
        ]);

        let mut assets = Vec::new();
        let mut inp_records = BTreeMap::new();
        let mut prv_primary = Vec::new();
        let mut prv_lookup = Vec::new();

        // 47 synthetic stills (ISA07532..ISA07578), 12 with face boxes (including ISA07533 with 2 faces).
        for i in 0..47usize {
            let num = 7532 + i;
            let stem = format!("ISA{num:05}");
            let id = stem.clone();
            let has_face = i == 1 || (10..21).contains(&i);
            let faces = if i == 1 {
                vec![
                    FaceDetectionEntry {
                        pts: 0,
                        x: 1500,
                        y: 1200,
                        width: 450,
                        height: 450,
                        score_or_id: 1,
                        raw_bytes: vec![0; 16],
                    },
                    FaceDetectionEntry {
                        pts: 0,
                        x: 2400,
                        y: 1180,
                        width: 420,
                        height: 420,
                        score_or_id: 2,
                        raw_bytes: vec![0; 16],
                    },
                ]
            } else if has_face {
                vec![FaceDetectionEntry {
                    pts: 0,
                    x: 1800,
                    y: 1000,
                    width: 400,
                    height: 400,
                    score_or_id: 1,
                    raw_bytes: vec![0; 16],
                }]
            } else {
                Vec::new()
            };
            let jpeg_id = 2000 + i as u32 * 2;
            let raw_id = jpeg_id + 1;
            assets.push(MediaAsset {
                id: id.clone(),
                display_index: Some((i + 1) as u32),
                stem: stem.clone(),
                kind: MediaKind::RawArw,
                timestamp: ts,
                duration_ms: 0,
                inp_jpeg_id: Some(jpeg_id),
                inp_raw_id: Some(raw_id),
                inp_video_id: None,
                prv_index: Some(i),
                jpeg_status: Some(OnDiskStatus::Missing),
                raw_status: Some(OnDiskStatus::Present),
                video_status: None,
                jpeg_db_path: Some(format!("100MSDCF/{stem}.JPG")),
                jpeg_db_size: Some(15_000_000),
                raw_path: Some(PathBuf::from(format!("SYNTH:/DCIM/100MSDCF/{stem}.ARW"))),
                raw_db_size: Some(24_000_000),
                raw_disk_size: Some(24_000_000),
                video_path: None,
                video_thumb_path: None,
                video_xml_path: None,
                video_db_size: None,
                video_disk_size: None,
                umid: None,
                metadata_record_id: has_face.then_some(5000 + i as u32),
                face_timescale: 1,
                faces,
                arw_meta: Some(synthetic_arw_meta(if i == 1 { 8 } else { 1 })),
                mp4_meta: None,
            });
            inp_records.insert(
                jpeg_id,
                InpRecord {
                    id: jpeg_id,
                    rec_type: 0x0011,
                    parent_id: 2,
                    subtype: 0,
                    created_raw: Some(ts_raw),
                    modified_raw: Some(ts_raw),
                    alloc_bytes: 128,
                    block_count: 1,
                    raw_length: 96,
                    body: InpRecordBody::Media(MediaEntryRecord {
                        file_size: 15_000_000,
                        duration_ms: 0,
                        profile_index: 1,
                        flags_or_seq: [0; 8],
                        capture_local_raw: ts_raw,
                        modify_local_raw: ts_raw,
                        root_dir_id: 1,
                        relative_path: format!("100MSDCF/{stem}.JPG"),
                        timezone_offset_min: Some(420),
                        linked_raw_id: Some(raw_id),
                        linked_jpeg_id: None,
                        metadata_record_id: has_face.then_some(5000 + i as u32),
                        video_created_utc_raw: None,
                        umid: None,
                    }),
                    raw_tlvs: Vec::new(),
                },
            );
            prv_primary.push(PrvPrimaryEntry {
                index: i,
                media_key: i as u32 + 1,
                kind_flags: 0x0100,
                kind: PrvItemKind::Still,
                capture_local: ts,
                capture_local_raw: ts_raw,
                inp_record_id: jpeg_id,
                display_index: (i + 1) as u32,
                flags: 0,
                timezone_offset_min: 420,
            });
            prv_lookup.push(PrvLookupEntry {
                index: i,
                key: i as u32 + 1,
                flags_or_parent: 0,
                inp_record_id: jpeg_id,
            });
        }

        // 1 synthetic video (C0001) with 16 face timeline samples.
        let video_faces: Vec<FaceDetectionEntry> = (0..16u32)
            .map(|f| FaceDetectionEntry {
                pts: f * 1000,
                x: 600,
                y: 300,
                width: 240,
                height: 240,
                score_or_id: 1,
                raw_bytes: vec![0; 16],
            })
            .collect();
        assets.push(MediaAsset {
            id: "C0001".into(),
            display_index: Some(48),
            stem: "C0001".into(),
            kind: MediaKind::VideoMp4,
            timestamp: ts,
            duration_ms: 12_500,
            inp_jpeg_id: None,
            inp_raw_id: None,
            inp_video_id: Some(3000),
            prv_index: Some(47),
            jpeg_status: None,
            raw_status: None,
            video_status: Some(OnDiskStatus::Present),
            jpeg_db_path: None,
            jpeg_db_size: None,
            raw_path: None,
            raw_db_size: None,
            raw_disk_size: None,
            video_path: Some(PathBuf::from("SYNTH:/PRIVATE/M4ROOT/CLIP/C0001.MP4")),
            video_thumb_path: None,
            video_xml_path: None,
            video_db_size: Some(42_000_000),
            video_disk_size: Some(42_000_000),
            umid: Some("060A2B3401010105".into()),
            metadata_record_id: Some(5999),
            face_timescale: 1000,
            faces: video_faces,
            arw_meta: None,
            mp4_meta: None,
        });

        let files: Vec<CardFileEntry> = (0..30usize)
            .map(|i| CardFileEntry {
                relative_path: if i == 0 {
                    "AVF_INFO\\AVIN0001.INP".into()
                } else {
                    format!("DCIM\\100MSDCF\\ISA{:05}.ARW", 7532 + i)
                },
                full_path: PathBuf::from(format!("SYNTH:/file_{i}")),
                category: "DCIM RAW (.ARW)".into(),
                extension: "ARW".into(),
                size: 24_000_000,
            })
            .collect();

        let card = SonyCard {
            root: PathBuf::from("SYNTH:/"),
            avf_inp: Some(AvfInpDatabase {
                header: AvfInpHeader {
                    header_block_size: 4096,
                    header_data_len: 1024,
                    version_major: 2,
                    version_minor: 0,
                    created_utc_raw: Some(ts_raw),
                    modified_utc_raw: Some(ts_raw),
                    uuid: Some(uuid),
                    timezone_offset_min: Some(420),
                    profile_table_record_id: None,
                    root_dirs: vec![
                        RootDirEntry { dir_id: 1, name: "DCIM".into() },
                        RootDirEntry { dir_id: 2, name: "AVCHD".into() },
                        RootDirEntry { dir_id: 3, name: "M4ROOT".into() },
                    ],
                    slot_pool: None,
                    thumbnail_file: None,
                    tlvs: Vec::new(),
                },
                records: inp_records,
                total_file_bytes: 33_554_432,
                bnp_matches: Some(true),
                bnp_size: Some(33_554_432),
                shadow_regions: vec![
                    ShadowDbRegion {
                        offset: 0x001a_0000,
                        version_major: 2,
                        version_minor: 0,
                        created_utc: Some(ts),
                        modified_utc: Some(ts),
                        uuid: Some(uuid),
                        used_slots: Some(48),
                    },
                    ShadowDbRegion {
                        offset: 0x0034_0000,
                        version_major: 2,
                        version_minor: 0,
                        created_utc: Some(ts),
                        modified_utc: Some(ts),
                        uuid: Some(uuid),
                        used_slots: Some(40),
                    },
                ],
            }),
            avf_prv: Some(PrvIndex {
                header: PrvHeader {
                    total_display_items: 48,
                    db_uuid: uuid,
                    last_update_utc: ts,
                    still_summary: PrvCategorySummary {
                        timezone_offset_min: 420,
                        timestamp: ts,
                        count: 47,
                        folder_inp_id: None,
                    },
                    video_summary: PrvCategorySummary {
                        timezone_offset_min: 420,
                        timestamp: ts,
                        count: 1,
                        folder_inp_id: None,
                    },
                    overall_timestamp: ts,
                    overall_still_count: 47,
                    overall_video_count: 1,
                    next_display_index: 49,
                },
                primary_entries: prv_primary,
                lookup_entries: prv_lookup,
                total_file_bytes: 65536,
            }),
            avf_int: Some(IntThumbnails {
                total_file_bytes: 2_457_600,
                thumb_width: 160,
                thumb_height: 120,
                slot_bytes: 12288,
                total_slots: 200,
                allocated_count: 0,
                thumbnails: Vec::new(),
                slack_regions: Vec::new(),
            }),
            m4root: Some(M4RootDatabase {
                media_profile: Some(MediaProfile {
                    created_at: "2026-12-19T08:34:05+07:00".into(),
                    version: "2.00".into(),
                    system_id: "SONY".into(),
                    system_kind: "ILCE".into(),
                    master_version: "1.0".into(),
                    media_id: "0001".into(),
                    media_kind: "SD".into(),
                    media_name: "CARD".into(),
                    materials: Vec::new(),
                    raw_xml: "<MediaProfile/>".into(),
                }),
                status_bin: Some(vec![0u8; 64]),
                sidecars: Vec::new(),
                thumbnail_files: Vec::new(),
                clip_files: vec![PathBuf::from("SYNTH:/PRIVATE/M4ROOT/CLIP/C0001.MP4")],
            }),
            avchd: Some(AvchdDatabase {
                index_bdm: Some(IndexBdm {
                    magic: "INDX0200".into(),
                    indexes_start: 0x40,
                    ext_data_start: 0x100,
                    app_info_bytes: Vec::new(),
                    indexes_bytes: Vec::new(),
                    extensions: vec![IndexExtension {
                        id1: 0x1000,
                        id2: 0x1000,
                        offset: 0x100,
                        length: 0x80,
                        magic: "IDEX".into(),
                        maker_id: Some(0x103),
                        maker_model_code: Some(0x0001),
                        timestamp: Some(ts),
                        device_tag: Some("DSLR-00002G_MC1".into()),
                    }],
                    total_file_bytes: 512,
                }),
                movie_obj_bdm: None,
                clipinf_files: Vec::new(),
                playlist_files: Vec::new(),
                stream_files: Vec::new(),
            }),
            assets,
            files,
            storage_buckets: vec![
                StorageBucket { label: "DCIM RAW (.ARW)".into(), file_count: 47, bytes: 1_128_000_000 },
                StorageBucket { label: "M4ROOT (XAVC S)".into(), file_count: 1, bytes: 42_000_000 },
            ],
            total_bytes: 1_170_000_000,
            integrity: IntegrityReport {
                total_assets: 48,
                still_count: 47,
                video_count: 1,
                deleted_jpg_count: 47,
                present_arw_count: 47,
                missing_arw_count: 0,
                present_mp4_count: 1,
                missing_mp4_count: 0,
                orphan_disk_files: Vec::new(),
                inp_bnp_parity: Some(true),
                uuid_inp_prv_match: Some(true),
                umid_all_match: Some(true),
                face_tagged_assets: 13,
                total_face_boxes: 29,
                shadow_db_count: 1,
            },
        };

        let mut s = AppState::new(None);
        s.card_path = Some(PathBuf::from("SYNTH:/"));
        s.card = Some(card);
        s.selected_asset_idx = Some(0);
        s.nav = NavSection::Overview;
        s.hex_file_label = "AVF_INFO\\AVIN0001.INP".into();
        s.hex_slice = Some(HexSlice {
            path: "AVF_INFO\\AVIN0001.INP".into(),
            offset: 0,
            total_size: 2048,
            bytes: (0..512).map(|i| (i & 0xff) as u8).collect(),
        });

        // Seed synthetic thumbnails, previews, metadata, and RGB histogram for inspector & lightbox tests.
        let rgba_4x4 = vec![128u8; 4 * 4 * 4];
        let hist = sony_card::arw::RgbHistogram::from_rgba(&rgba_4x4);
        let px = rune::Pixels::from_rgba(4, 4, rgba_4x4);
        for stem in ["ISA07532", "ISA07533"] {
            let orient = if stem == "ISA07533" { 8 } else { 1 };
            s.thumbs.insert(stem.into(), px.clone());
            s.arw_metas.insert(stem.into(), synthetic_arw_meta(orient));
            s.histograms.insert(stem.into(), hist.clone());
            let (pw, ph) = if orient == 8 { (1080, 1616) } else { (1616, 1080) };
            s.previews.insert(
                format!("{stem}:preview"),
                crate::state::CachedPreview {
                    pixels: px.clone(),
                    width: pw,
                    height: ph,
                    histogram: hist.clone(),
                },
            );
            s.previews.insert(
                format!("{stem}:raw:c1:l1:wbAsShot"),
                crate::state::CachedPreview {
                    pixels: px.clone(),
                    width: pw,
                    height: ph,
                    histogram: hist.clone(),
                },
            );
        }
        s
    }

    #[test]
    fn headless_runtime_renders_overview_and_switches_to_hex() {
        let state = synthetic_app_state();
        let mut rt = Runtime::new(state, views::root_view, (1280.0, 820.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Card Overview"), "missing Card Overview in tree");
        assert!(a11y.contains("Hex Inspector"), "missing Hex Inspector in tree");

        let mut s2 = synthetic_app_state();
        s2.nav = NavSection::HexViewer;
        let mut rt2 = Runtime::new(s2, views::root_view, (1280.0, 820.0), Env::new(true, 1.0));
        let _ = rt2.frame(0.016);
        let a11y2 = format!("{}", rt2.accessibility_json());
        assert!(a11y2.contains("Offset") || a11y2.contains("Hex"), "missing hex view");
    }

    #[test]
    fn gallery_filters_and_sorting_work() {
        let mut s = synthetic_app_state();
        assert_eq!(s.filtered_asset_indices().len(), 48);

        s.media_filter = MediaFilter::Video;
        assert_eq!(s.filtered_asset_indices().len(), 1);

        s.media_filter = MediaFilter::HasFaces;
        assert_eq!(s.filtered_asset_indices().len(), 13);

        s.media_filter = MediaFilter::DeletedJpg;
        assert_eq!(s.filtered_asset_indices().len(), 47);

        s.media_filter = MediaFilter::All;
        s.search = rune::TextEdit::new("ISA07533");
        assert_eq!(s.filtered_asset_indices().len(), 1);

        s.search = rune::TextEdit::new("");
        assert!(s.select_by_stem("ISA07533"));
        assert_eq!(s.selected_asset().unwrap().stem, "ISA07533");
    }

    #[test]
    fn headless_gallery_renders_thumbs_and_inspector() {
        let mut s = synthetic_app_state();
        s.nav = NavSection::Gallery;
        let mut rt = Runtime::new(s, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("ISA07532"), "missing ISA07532 in gallery");
        assert!(a11y.contains("RGB Histogram"), "missing RGB Histogram in inspector");
    }

    #[test]
    fn face_box_orientation_transform_matches_exif() {
        // Landscape sensor 6000x4000, box at (1000, 500) size (600, 400)
        let b1 = state::transform_face_box(1000, 500, 600, 400, 6000.0, 4000.0, 1, "F1".into());
        assert!((b1.x - 1000.0 / 6000.0).abs() < 1e-4);
        assert!((b1.y - 500.0 / 4000.0).abs() < 1e-4);
        assert!((b1.w - 600.0 / 6000.0).abs() < 1e-4);
        assert!((b1.h - 400.0 / 4000.0).abs() < 1e-4);

        // Orientation 8 (270° CW): swaps x/y axes and flips y
        let b8 = state::transform_face_box(1000, 500, 600, 400, 6000.0, 4000.0, 8, "F1".into());
        assert!((b8.x - 500.0 / 4000.0).abs() < 1e-4);
        assert!((b8.y - (6000.0 - 1600.0) / 6000.0).abs() < 1e-4);
        assert!((b8.w - 400.0 / 4000.0).abs() < 1e-4);
        assert!((b8.h - 600.0 / 6000.0).abs() < 1e-4);
    }

    #[test]
    fn headless_lightbox_and_video_views_render() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        let mut rt = Runtime::new(s, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("ISA07533"), "missing ISA07533 in lightbox");
        assert!(a11y.contains("Faces"), "missing Faces toggle");

        let mut sv = synthetic_app_state();
        assert!(sv.select_by_stem("C0001"));
        sv.nav = NavSection::Viewer;
        let mut rtv = Runtime::new(sv, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
        let _ = rtv.frame(0.016);
        let a11yv = format!("{}", rtv.accessibility_json());
        assert!(a11yv.contains("C0001"), "missing C0001 in video player");
        assert!(a11yv.contains("Face Timeline"), "missing Face Timeline");
    }

    #[test]
    fn every_nav_section_renders_cleanly() {
        let sections = [
            (NavSection::Home, "Open Sony Card Folder"),
            (NavSection::Overview, "Database Integrity Audit"),
            (NavSection::Gallery, "ISA07532"),
            (NavSection::Viewer, "Faces"),
            (NavSection::DbInp, "Active Record Browser"),
            (NavSection::DbPrv, "Playback Quick-Index Header"),
            (NavSection::DbInt, "Thumbnail Pool"),
            (NavSection::DbM4Root, "MEDIAPRO.XML"),
            (NavSection::DbAvchd, "DSLR-00002G_MC1"),
            (NavSection::HexViewer, "Offset"),
        ];
        for (nav, expected) in sections {
            let mut s = synthetic_app_state();
            s.nav = nav;
            let mut rt = Runtime::new(s, views::root_view, (1400.0, 860.0), Env::new(true, 1.0));
            let _ = rt.frame(0.016);
            let a11y = format!("{}", rt.accessibility_json());
            assert!(
                a11y.contains(expected),
                "section {nav:?} missing expected text {expected:?}"
            );
        }
    }

    #[test]
    fn theme_toggle_and_hex_paging_work() {
        let tmp = std::env::temp_dir().join(format!(
            "sony_db_viewer_hex_test_{}.bin",
            std::process::id()
        ));
        std::fs::write(&tmp, vec![0xABu8; 2048]).expect("write temp hex file");
        let mut s = synthetic_app_state();
        assert!(s.dark);
        s.dark = false;
        assert!(!s.dark);
        s.hex_file_path = Some(tmp.clone());
        s.hex_file_label = "test.bin".into();
        s.hex_offset = 0;
        s.step_hex_offset(512);
        assert_eq!(s.hex_offset, 512);
        s.step_hex_offset(-512);
        assert_eq!(s.hex_offset, 0);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn gallery_and_other_panes_scroll_with_mouse_wheel() {
        let assert_scrolls = |rt: &mut Runtime<AppState>, key: &str, min_max: f64, dy: f32| {
            rt.frame(0.0);
            rt.frame(1.0 / 60.0);
            let max_y = rt.scroll_max_f64(key).map(|(_, m)| m).unwrap_or(0.0);
            assert!(
                max_y > min_max,
                "expected {key} scroll_max > {min_max}, got {max_y}"
            );
            let info = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing element {key}"));
            let cx = info.rect[0] + info.rect[2] * 0.5;
            let cy = info.rect[1] + info.rect[3] * 0.5;
            rt.wheel(cx, cy, dy);
            for _ in 0..10 {
                rt.frame(1.0 / 60.0);
            }
            let off_y = rt.scroll_offset_f64(key).map(|(_, o)| o).unwrap_or(0.0);
            assert!(
                off_y > 10.0,
                "expected {key} to scroll after wheel({dy}) at ({cx},{cy}), got offset {off_y} (max {max_y})"
            );
        };

        let mut s_gallery = synthetic_app_state();
        s_gallery.nav = NavSection::Gallery;
        let mut rt_gallery =
            Runtime::new(s_gallery, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        assert_scrolls(&mut rt_gallery, "gallery-scroll", 500.0, -240.0);
        assert_scrolls(&mut rt_gallery, "inspector-scroll", 0.0, -120.0);

        let mut s_overview = synthetic_app_state();
        s_overview.nav = NavSection::Overview;
        let mut rt_overview =
            Runtime::new(s_overview, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        assert_scrolls(&mut rt_overview, "overview-scroll", 0.0, -120.0);

        let mut s_inp = synthetic_app_state();
        s_inp.nav = NavSection::DbInp;
        let mut rt_inp = Runtime::new(s_inp, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        assert_scrolls(&mut rt_inp, "db-inp-scroll", 0.0, -120.0);
        assert_scrolls(&mut rt_inp, "db-inp-list-scroll", 0.0, -120.0);
    }

    #[test]
    fn default_startup_opens_main_menu_without_hardcoded_card() {
        let s = AppState::new(None);
        assert_eq!(s.nav, NavSection::Home);
        assert!(s.card.is_none());
        assert!(s.card_path.is_none());

        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        let _ = rt.frame(0.016);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Open Sony Card Folder"), "missing open button");
        assert!(a11y.contains("Detected Sony Cards"), "missing detected section");
        assert!(a11y.contains("Recent Folders"), "missing recent section");
        assert!(a11y.contains("Sony Alpha"), "missing Sony Alpha hero text");
    }

    #[test]
    fn recent_cards_persistence_round_trips_and_deduplicates() {
        let tmp = std::env::temp_dir().join(format!(
            "sony_db_viewer_recent_test_{}.txt",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);
        assert!(state::load_recent_cards_from(&tmp).is_empty());

        let mut list = Vec::new();
        for i in 0..10 {
            state::record_recent_card_to(
                Some(&tmp),
                &mut list,
                PathBuf::from(format!(r"C:\Cards\Card{i}")),
            );
        }
        assert_eq!(list.len(), state::MAX_RECENT_CARDS);
        assert_eq!(list[0], PathBuf::from(r"C:\Cards\Card9"));

        // Re-record an existing entry -> moves to front, no duplicate.
        state::record_recent_card_to(
            Some(&tmp),
            &mut list,
            PathBuf::from(r"C:\Cards\Card5"),
        );
        assert_eq!(list.len(), state::MAX_RECENT_CARDS);
        assert_eq!(list[0], PathBuf::from(r"C:\Cards\Card5"));

        let reloaded = state::load_recent_cards_from(&tmp);
        assert_eq!(reloaded, list);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn close_card_clears_state_and_returns_to_main_menu() {
        let mut s = synthetic_app_state();
        assert!(s.card.is_some());
        assert_ne!(s.nav, NavSection::Home);

        s.close_card();
        assert!(s.card.is_none());
        assert!(s.card_path.is_none());
        assert!(s.selected_asset_idx.is_none());
        assert_eq!(s.nav, NavSection::Home);
    }

    #[test]
    fn main_menu_scrolls_on_short_window() {
        let s = AppState::new(None);
        let mut rt = Runtime::new(s, views::root_view, (1100.0, 520.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let max_y = rt.scroll_max_f64("home-scroll").map(|(_, m)| m).unwrap_or(0.0);
        assert!(max_y > 0.0, "expected home-scroll to overflow at 520px height, got {max_y}");
        let info = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("home-scroll"))
            .expect("missing home-scroll");
        let cx = info.rect[0] + info.rect[2] * 0.5;
        let cy = info.rect[1] + info.rect[3] * 0.5;
        rt.wheel(cx, cy, -180.0);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let off_y = rt.scroll_offset_f64("home-scroll").map(|(_, o)| o).unwrap_or(0.0);
        assert!(off_y > 10.0, "expected home-scroll to move, got {off_y}");
    }

    #[test]
    fn lightbox_pinch_ctrl_wheel_and_two_finger_pan_work() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        // Touchpad / touchscreen pinch anchored right-of-center & above-center
        rt.magnify_event(
            rune::MagnifyEvent::new(0.5)
                .at(cx + 80.0, cy - 40.0)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.zoom > 1.4,
            "expected zoom > 1.4 after pinch, got {}",
            rt.state.zoom
        );
        assert!(
            rt.state.pan.0 < 0.0,
            "expected pan.0 < 0 to anchor right-of-center pinch, got {:?}",
            rt.state.pan
        );

        let pan_before = rt.state.pan;
        rt.wheel_event(
            rune::WheelEvent::new(40.0, -30.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert!(
            (rt.state.pan.0 - (pan_before.0 + 40.0)).abs() < 0.5
                && (rt.state.pan.1 - (pan_before.1 - 30.0)).abs() < 0.5,
            "expected two-finger pan delta (40, -30), before={pan_before:?}, after={:?}",
            rt.state.pan
        );

        // Ctrl+wheel zooms back out
        let zoom_before = rt.state.zoom;
        rt.magnify_event(rune::MagnifyEvent::new(-0.6).at(cx, cy).wheel(true));
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.zoom < zoom_before,
            "expected Ctrl+wheel to zoom out from {zoom_before}, got {}",
            rt.state.zoom
        );
    }

    #[test]
    fn lightbox_swipe_navigates_at_fit_and_ignores_momentum() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07533"));
        let start_idx = s.selected_asset_idx.unwrap();
        s.nav = NavSection::Viewer;
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        // 2-finger touchpad swipe left
        rt.wheel_event(
            rune::WheelEvent::new(-45.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Began),
        );
        rt.wheel_event(
            rune::WheelEvent::new(-45.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx,
            Some(start_idx + 1),
            "expected swipe left to advance asset"
        );

        // Trailing momentum event must not double-skip
        rt.wheel_event(
            rune::WheelEvent::new(-120.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .momentum(true)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx,
            Some(start_idx + 1),
            "momentum must not double-skip"
        );

        rt.wheel_event(
            rune::WheelEvent::new(0.0, 0.0)
                .at(cx, cy)
                .precise(true)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(1.0 / 60.0);

        // 1-finger touchscreen swipe right -> back to start_idx
        rt.touch(1, rune::TouchPhase::Started, cx - 80.0, cy, 0.0);
        rt.touch(1, rune::TouchPhase::Moved, cx + 60.0, cy, 0.02);
        rt.touch(1, rune::TouchPhase::Ended, cx + 60.0, cy, 0.04);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx,
            Some(start_idx),
            "expected touch swipe right to go back"
        );
    }

    #[test]
    fn lightbox_touch_pinch_zooms_image() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        rt.touch(1, rune::TouchPhase::Started, cx - 40.0, cy, 0.0);
        rt.touch(2, rune::TouchPhase::Started, cx + 40.0, cy, 0.01);
        rt.touch(1, rune::TouchPhase::Moved, cx - 90.0, cy, 0.02);
        rt.touch(2, rune::TouchPhase::Moved, cx + 90.0, cy, 0.03);
        rt.touch(1, rune::TouchPhase::Ended, cx - 90.0, cy, 0.04);
        rt.touch(2, rune::TouchPhase::Ended, cx + 90.0, cy, 0.05);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rt.state.zoom > 1.2,
            "expected touch pinch to zoom image above 1.2, got {}",
            rt.state.zoom
        );
    }

    #[test]
    fn gallery_pinch_adjusts_column_density_within_bounds() {
        let mut s = synthetic_app_state();
        s.nav = NavSection::Gallery;
        assert_eq!(s.gallery_cols, 4);
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let vp = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("gallery-scroll"))
            .expect("missing gallery-scroll");
        let cx = vp.rect[0] + vp.rect[2] * 0.5;
        let cy = vp.rect[1] + vp.rect[3] * 0.5;

        // Pinch out -> bigger cards -> fewer columns (4 -> 3)
        rt.magnify_event(
            rune::MagnifyEvent::new(0.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Began),
        );
        rt.magnify_event(
            rune::MagnifyEvent::new(0.3)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.magnify_event(
            rune::MagnifyEvent::new(0.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 3);

        // Pinch in twice -> smaller cards -> more columns (3 -> 5)
        rt.magnify_event(
            rune::MagnifyEvent::new(-0.5)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.magnify_event(
            rune::MagnifyEvent::new(0.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 5);

        // Extreme pinches clamp cleanly to 2..=6
        rt.magnify_event(
            rune::MagnifyEvent::new(-2.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 6);

        rt.magnify_event(
            rune::MagnifyEvent::new(3.0)
                .at(cx, cy)
                .phase(rune::GesturePhase::Moved),
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.gallery_cols, 2);
    }

    #[test]
    fn touch_edge_swipes_reveal_closed_sidebar_and_inspector() {
        let mut s = synthetic_app_state();
        s.nav = NavSection::Gallery;
        s.sidebar.set_open(false);
        s.inspector.set_open(false);
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.sidebar.is_open());
        assert!(!rt.state.inspector.is_open());

        // Left edge swipe inward reveals Sidebar
        rt.touch(1, rune::TouchPhase::Started, 6.0, 400.0, 0.0);
        rt.touch(1, rune::TouchPhase::Moved, 90.0, 400.0, 0.02);
        rt.touch(1, rune::TouchPhase::Ended, 90.0, 400.0, 0.04);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.sidebar.is_open(), "expected left edge swipe to open sidebar");

        // Right edge swipe inward reveals Inspector
        rt.touch(2, rune::TouchPhase::Started, 1354.0, 400.0, 0.10);
        rt.touch(2, rune::TouchPhase::Moved, 1260.0, 400.0, 0.12);
        rt.touch(2, rune::TouchPhase::Ended, 1260.0, 400.0, 0.14);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.inspector.is_open(),
            "expected right edge swipe to open inspector"
        );
    }

    #[test]
    fn lightbox_drag_pan_tracks_pointer_one_to_one_across_multiple_moves() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07533"));
        s.nav = NavSection::Viewer;
        s.lightbox_zoom_by(2.5, None);
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        // Multi-step mouse/touchpad drag: 10 steps of (+5, -3) = total (+50, -30)
        rt.pointer_down(cx, cy);
        for i in 1..=10 {
            rt.pointer_move(cx + 5.0 * i as f32, cy - 3.0 * i as f32);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(cx + 50.0, cy - 30.0);
        rt.frame(1.0 / 60.0);
        assert!(
            (rt.state.pan.0 - 50.0).abs() < 1.5 && (rt.state.pan.1 - (-30.0)).abs() < 1.5,
            "expected 1:1 mouse/touchpad drag pan (+50, -30), got {:?}",
            rt.state.pan
        );

        // Multi-step 1-finger touch pan while zoomed: 10 steps of (-4, +2) = total (-40, +20)
        let pan_before = rt.state.pan;
        rt.touch(1, rune::TouchPhase::Started, cx, cy, 0.0);
        for i in 1..=10 {
            rt.touch(
                1,
                rune::TouchPhase::Moved,
                cx - 4.0 * i as f32,
                cy + 2.0 * i as f32,
                0.01 * i as f64,
            );
            rt.frame(1.0 / 60.0);
        }
        rt.touch(1, rune::TouchPhase::Ended, cx - 40.0, cy + 20.0, 0.11);
        rt.frame(1.0 / 60.0);
        assert!(
            (rt.state.pan.0 - (pan_before.0 - 40.0)).abs() < 1.5
                && (rt.state.pan.1 - (pan_before.1 + 20.0)).abs() < 1.5,
            "expected 1:1 touch drag pan delta (-40, +20) from {pan_before:?}, got {:?}",
            rt.state.pan
        );

        // Small touch wiggle at Fit zoom (total +20 pt < 55 pt threshold) must NOT swipe
        rt.state.lightbox_reset_view();
        rt.frame(1.0 / 60.0);
        let idx_before = rt.state.selected_asset_idx;
        rt.touch(2, rune::TouchPhase::Started, cx, cy, 0.2);
        for i in 1..=10 {
            rt.touch(
                2,
                rune::TouchPhase::Moved,
                cx + 2.0 * i as f32,
                cy,
                0.2 + 0.01 * i as f64,
            );
            rt.frame(1.0 / 60.0);
        }
        rt.touch(2, rune::TouchPhase::Ended, cx + 20.0, cy, 0.31);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.selected_asset_idx, idx_before,
            "small 20pt multi-step touch drag must not falsely trigger swipe navigation"
        );
    }

    #[test]
    fn raw_profile_toggles_render_and_update_preview_cache_key() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07532"));
        s.nav = NavSection::Viewer;
        s.decode_mode = DecodeMode::Arw2Raw14Bit;

        let k_default = s.preview_cache_key("ISA07532");
        s.raw_opts.apply_sony_color_profile = false;
        let k_no_color = s.preview_cache_key("ISA07532");
        s.raw_opts.apply_sony_color_profile = true;
        s.raw_opts.apply_lens_profile = false;
        let k_no_lens = s.preview_cache_key("ISA07532");
        s.raw_opts.apply_lens_profile = true;
        s.raw_opts.wb_preset = sony_card::WbPresetChoice::Tungsten;
        let k_tungsten = s.preview_cache_key("ISA07532");

        assert_ne!(k_default, k_no_color);
        assert_ne!(k_default, k_no_lens);
        assert_ne!(k_default, k_tungsten);

        s.raw_opts = sony_card::RawDevelopOptions::default();
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Color: Sony"), "missing Color: Sony toggle");
        assert!(a11y.contains("Lens: ON"), "missing Lens: ON toggle");
        assert!(a11y.contains("WB: As-Shot"), "missing WB: As-Shot toggle");
        assert!(
            a11y.contains("Sony SR2 & Lens Profile"),
            "missing Sony SR2 & Lens Profile inspector section"
        );
    }

    #[test]
    fn real_card_smoke_test_if_mounted() {
        let Some(path) = real_card_path() else {
            return;
        };
        let mut s = AppState::new(Some(path));
        assert!(s.card.is_some());
        s.nav = NavSection::Gallery;
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(a11y.contains("Media Gallery"));
    }

    #[test]
    fn stale_card_loaded_after_close_does_not_resurrect_card() {
        let mut s = AppState::new(None);
        let stale_gen = s.card_gen;
        let stale_card = synthetic_app_state().card.expect("synthetic card");
        let stale_path = stale_card.root.clone();
        s.close_card();
        let _ = s.tx.send(crate::state::BgMessage::CardLoaded {
            card_gen: stale_gen,
            path: stale_path,
            result: Ok(Box::new(stale_card)),
        });
        s.drain_bg();
        assert!(s.card.is_none(), "stale CardLoaded must not resurrect closed card");
        assert_eq!(s.nav, NavSection::Home);
        assert!(!s.loading_card);
    }

    #[test]
    fn out_of_order_card_loaded_does_not_overwrite_newer_card_or_error() {
        let mut s = synthetic_app_state();
        s.card_gen = 2;
        let stale_gen = 1;
        let card_b_root = s.card.as_ref().unwrap().root.clone();
        let mut card_a = s.card.clone().unwrap();
        card_a.root = PathBuf::from(r"Z:\CARD_A_STALE");
        s.loading_card = true;

        let _ = s.tx.send(crate::state::BgMessage::CardLoaded {
            card_gen: stale_gen,
            path: card_a.root.clone(),
            result: Ok(Box::new(card_a)),
        });
        let _ = s.tx.send(crate::state::BgMessage::CardLoaded {
            card_gen: stale_gen,
            path: PathBuf::from(r"Z:\CARD_A_ERR"),
            result: Err("stale failure".into()),
        });
        s.drain_bg();

        assert_eq!(
            s.card.as_ref().map(|c| c.root.clone()),
            Some(card_b_root),
            "stale CardLoaded must not overwrite newer card"
        );
        assert!(
            s.error_banner.is_none(),
            "stale CardLoaded error must not leak onto active card"
        );
    }

    #[test]
    fn stale_thumb_and_preview_messages_cannot_poison_new_card_or_closed_state() {
        let mut s = AppState::new(None);
        let stale_gen = s.card_gen;
        s.close_card();
        let hist = sony_card::arw::RgbHistogram::from_rgba(&[0, 0, 0, 255]);
        let _ = s.tx.send(crate::state::BgMessage::ThumbLoaded {
            card_gen: stale_gen,
            asset_id: "still-ISA07532".into(),
            pixels: Some((1, 1, vec![255, 0, 0, 255])),
            arw_meta: Some(Box::new(synthetic_arw_meta(1))),
            histogram: Some(Box::new(hist.clone())),
        });
        let _ = s.tx.send(crate::state::BgMessage::PreviewLoaded {
            card_gen: stale_gen,
            key: "still-ISA07532:preview".into(),
            result: Ok((1, 1, vec![0, 255, 0, 255], Box::new(hist))),
        });
        let _ = s.tx.send(crate::state::BgMessage::PreviewLoaded {
            card_gen: stale_gen,
            key: "still-ISA07533:preview".into(),
            result: Err("stale decode err".into()),
        });
        s.drain_bg();

        assert!(s.thumbs.is_empty(), "stale thumb poisoned closed state");
        assert!(s.arw_metas.is_empty(), "stale meta poisoned closed state");
        assert!(s.histograms.is_empty(), "stale histogram poisoned closed state");
        assert!(s.previews.is_empty(), "stale preview poisoned closed state");
        assert!(s.preview_errors.is_empty(), "stale preview error poisoned closed state");
    }

    #[test]
    fn failed_open_clears_old_card_and_shows_error_in_non_home_views() {
        let mut s = synthetic_app_state();
        s.nav = NavSection::Gallery;
        let missing = PathBuf::from(r"Z:\__nonexistent_sony_card_issue1__");
        s.load_card_sync_or_async(missing, false);

        assert!(s.card.is_none(), "failed open must clear previous card");
        assert!(s.card_path.is_none(), "failed open must clear card_path");
        assert!(s.hex_file_path.is_none(), "failed open must clear hex_file_path");
        assert!(s.error_banner.is_some(), "failed open must set error_banner");

        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let a11y = format!("{}", rt.accessibility_json());
        assert!(
            a11y.contains("Failed to open"),
            "error banner must be visible in Gallery view, got: {a11y}"
        );
        rt.click("btn-dismiss-error");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.error_banner.is_none());
    }

    #[test]
    fn app_state_new_with_nonexistent_path_surfaces_error_and_clears_card_path() {
        let missing = PathBuf::from(r"Z:\__nonexistent_sony_card_cli__");
        let s = AppState::new(Some(missing));
        assert!(s.card.is_none());
        assert!(s.card_path.is_none(), "phantom card_path must not remain");
        assert!(s.error_banner.is_some(), "missing CLI path must surface error");
    }

    #[test]
    fn stale_video_remux_result_does_not_clear_active_remux_state() {
        let mut s = synthetic_app_state();
        s.set_nav(NavSection::Viewer);
        s.video_asset_id = Some("vid-C0002".into());
        s.video_remux_state = VideoRemuxState::Remuxing { req_id: 2 };
        let _ = s.tx.send(crate::state::BgMessage::VideoRemuxed {
            card_gen: s.card_gen,
            req_id: 1,
            asset_id: "vid-C0001".into(),
            result: Err("stale clip error".into()),
        });
        let _ = s.tx.send(crate::state::BgMessage::VideoRemuxed {
            card_gen: s.card_gen,
            req_id: 1,
            asset_id: "vid-C0002".into(),
            result: Err("stale req_id error".into()),
        });
        s.drain_bg();
        assert_eq!(
            s.video_remux_state,
            VideoRemuxState::Remuxing { req_id: 2 },
            "stale VideoRemuxed must not clear active remux state"
        );
    }

    #[test]
    fn video_remux_arriving_outside_viewer_does_not_start_playback() {
        let mut s = synthetic_app_state();
        s.set_nav(NavSection::Gallery);
        s.video_asset_id = Some("vid-C0001".into());
        s.video_remux_state = VideoRemuxState::Remuxing { req_id: 1 };
        let fake_mp4 = std::env::temp_dir().join("sony_issue2_outside_viewer.mp4");
        let _ = s.tx.send(crate::state::BgMessage::VideoRemuxed {
            card_gen: s.card_gen,
            req_id: 1,
            asset_id: "vid-C0001".into(),
            result: Ok(fake_mp4),
        });
        s.drain_bg();
        assert!(
            s.video_player.is_none(),
            "VideoRemuxed arriving outside Viewer must not create/play background video player"
        );
    }

    #[test]
    fn leaving_viewer_or_selecting_still_tears_down_video_state() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("C0001"));
        s.set_nav(NavSection::Viewer);
        s.video_asset_id = Some("vid-C0001".into());
        s.video_remux_state = VideoRemuxState::Remuxed {
            note: "remuxed".into(),
        };
        s.video_last_time = 12.5;
        s.video_rtmd_frame = Some(42);

        s.set_nav(NavSection::Gallery);
        assert!(s.video_asset_id.is_none());
        assert!(s.video_player.is_none());
        assert_eq!(s.video_remux_state, VideoRemuxState::Idle);
        assert_eq!(s.video_last_time, 0.0);
        assert!(s.video_rtmd_frame.is_none());

        // Also switching from video to a still photo while in Viewer stops video state.
        s.set_nav(NavSection::Viewer);
        s.video_asset_id = Some("vid-C0001".into());
        s.video_remux_state = VideoRemuxState::Remuxing { req_id: 9 };
        assert!(s.select_by_stem("ISA07532"));
        s.ensure_selected_preview();
        assert!(s.video_asset_id.is_none());
        assert_eq!(s.video_remux_state, VideoRemuxState::Idle);
    }

    #[test]
    fn remux_temp_path_distinguishes_same_stem_across_cards() {
        let base = std::env::temp_dir().join(format!("sony_remux_key_test_{}", std::process::id()));
        let dir_a = base.join("card_a");
        let dir_b = base.join("card_b");
        let _ = std::fs::create_dir_all(&dir_a);
        let _ = std::fs::create_dir_all(&dir_b);
        let a = dir_a.join("C0001.MP4");
        let b = dir_b.join("C0001.MP4");
        std::fs::write(&a, b"card-a-video").unwrap();
        std::fs::write(&b, b"card-b-video").unwrap();
        let pa = crate::state::remux_temp_path(&a, "C0001");
        let pb = crate::state::remux_temp_path(&b, "C0001");
        let _ = std::fs::remove_dir_all(&base);
        assert_ne!(
            pa, pb,
            "same-stem videos from different cards must map to distinct temp paths"
        );
    }

    #[test]
    fn retry_video_remux_transitions_from_failed() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("C0001"));
        if let Some(card) = &mut s.card
            && let Some(v) = card.assets.iter_mut().find(|a| a.stem == "C0001")
        {
            v.video_path = Some(PathBuf::from(r"Z:\__missing_retry_clip__.MP4"));
        }
        s.set_nav(NavSection::Viewer);
        s.video_remux_state = VideoRemuxState::Failed {
            error: "boom".into(),
        };
        s.retry_video_remux();
        assert!(
            matches!(s.video_remux_state, VideoRemuxState::Remuxing { .. }),
            "retry_video_remux must transition Failed -> Remuxing"
        );
        // Cleanly drain the background failure so no stray thread holds state.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while matches!(s.video_remux_state, VideoRemuxState::Remuxing { .. })
            && std::time::Instant::now() < deadline
        {
            let _ = s.drain_bg();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        s.stop_video_player();
    }

    #[test]
    fn out_of_order_preview_loaded_does_not_overwrite_active_histogram() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07532"));
        s.set_nav(NavSection::Viewer);
        s.decode_mode = DecodeMode::Arw2Raw14Bit;
        let raw_key = s.preview_cache_key("ISA07532");
        let jpeg_key = "ISA07532:preview".to_string();

        // Red histogram for active RAW mode, blue histogram for stale EmbeddedPreview mode.
        let hist_raw = sony_card::arw::RgbHistogram::from_rgba(&[255, 0, 0, 255]);
        let hist_jpeg = sony_card::arw::RgbHistogram::from_rgba(&[0, 0, 255, 255]);

        let _ = s.tx.send(crate::state::BgMessage::PreviewLoaded {
            card_gen: s.card_gen,
            key: raw_key,
            result: Ok((1, 1, vec![255, 0, 0, 255], Box::new(hist_raw.clone()))),
        });
        let _ = s.tx.send(crate::state::BgMessage::PreviewLoaded {
            card_gen: s.card_gen,
            key: jpeg_key,
            result: Ok((1, 1, vec![0, 0, 255, 255], Box::new(hist_jpeg))),
        });
        s.drain_bg();

        let active = s
            .active_histogram("ISA07532")
            .expect("active histogram present");
        assert_eq!(
            active.r[255], hist_raw.r[255],
            "late EmbeddedPreview must not overwrite active RAW histogram"
        );
        // Switching decode mode back to EmbeddedPreview surfaces its own cached histogram.
        s.decode_mode = DecodeMode::EmbeddedPreview;
        let jpeg_active = s
            .active_histogram("ISA07532")
            .expect("embedded preview histogram present");
        assert_eq!(jpeg_active.b[255], 1);
    }

    #[test]
    fn retry_selected_preview_and_failed_thumbs_clear_error_states() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07532"));
        s.decode_mode = DecodeMode::EmbeddedPreview;
        let key = s.preview_cache_key("ISA07532");
        s.previews.remove(&key);
        s.preview_errors.insert(key.clone(), "transient IO".into());

        // While errored, ensure_selected_preview must not retry automatically.
        s.ensure_selected_preview();
        assert!(s.preview_errors.contains_key(&key));
        assert!(!s.pending_previews.contains(&key));

        // Explicit retry clears the error entry.
        if let Some(card) = &mut s.card
            && let Some(a) = card.assets.iter_mut().find(|a| a.id == "ISA07532")
        {
            a.raw_path = None;
        }
        s.retry_selected_preview();
        assert!(!s.preview_errors.contains_key(&key));

        s.failed_thumbs.insert("ISA07532".into());
        s.retry_failed_thumbs();
        assert!(s.failed_thumbs.is_empty());
    }

    #[test]
    fn stale_drive_scan_cannot_overwrite_newer_scan() {
        let mut s = AppState::new(None);
        let stale_gen = s.drive_scan_gen;
        s.scanning_drives = true;
        // Simulate a newer sync scan completing with empty/current list.
        s.scan_detected_cards_sync();
        let fake_card = sony_card::DetectedCard {
            path: PathBuf::from(r"Z:\STALE_USB"),
            has_avf_info: true,
            has_m4root: false,
            has_avchd: false,
            has_dcim: true,
            dcim_media_count: 0,
            summary: "stale scan".into(),
        };
        let _ = s.tx.send(crate::state::BgMessage::DrivesScanned {
            scan_gen: stale_gen,
            cards: vec![fake_card.clone()],
        });
        s.drain_bg();
        assert!(
            !s.detected_cards
                .iter()
                .any(|c| c.path.as_os_str() == r"Z:\STALE_USB"),
            "stale async DrivesScanned must not overwrite newer sync scan"
        );

        // Stale scan arriving while a newer async scan is running must not clear scanning_drives.
        s.drive_scan_gen = stale_gen + 5;
        s.scanning_drives = true;
        let _ = s.tx.send(crate::state::BgMessage::DrivesScanned {
            scan_gen: stale_gen + 4,
            cards: vec![fake_card],
        });
        s.drain_bg();
        assert!(
            s.scanning_drives,
            "stale DrivesScanned must not clear active scanning_drives"
        );
    }

    #[test]
    fn selecting_different_asset_resets_lightbox_zoom_pan_and_stops_video() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("C0001"));
        s.set_nav(NavSection::Viewer);
        s.video_asset_id = Some("vid-C0001".into());
        s.video_remux_state = VideoRemuxState::Remuxing { req_id: 5 };
        s.lightbox_zoom_by(2.5, None);
        s.lightbox_set_pan(40.0, -20.0);
        s.lightbox_swipe_accum = 30.0;
        s.lightbox_swipe_triggered = true;

        assert!(s.select_by_stem("ISA07532"));
        assert_eq!(s.zoom, 1.0, "selecting different asset must reset zoom");
        assert_eq!(s.pan, (0.0, 0.0), "selecting different asset must reset pan");
        assert_eq!(s.lightbox_swipe_accum, 0.0);
        assert!(!s.lightbox_swipe_triggered);
        assert!(s.video_asset_id.is_none(), "selecting different asset must stop video");
        assert_eq!(s.video_remux_state, VideoRemuxState::Idle);
    }

    #[test]
    fn close_and_reload_reset_gallery_pinch_accum() {
        let mut s = synthetic_app_state();
        s.gallery_pinch_accum = 0.19;
        s.close_card();
        assert_eq!(s.gallery_pinch_accum, 0.0);

        s.gallery_pinch_accum = -0.18;
        s.load_card_sync_or_async(PathBuf::from(r"Z:\__missing_issue5__"), false);
        assert_eq!(s.gallery_pinch_accum, 0.0);
    }

    #[test]
    fn jump_to_inp_record_clears_conflicting_type_filter() {
        let mut s = synthetic_app_state();
        let rec_id = s
            .card
            .as_ref()
            .and_then(|c| c.avf_inp.as_ref())
            .and_then(|db| db.records.values().find(|r| r.rec_type == 0x0011).map(|r| r.id))
            .expect("synthetic media record");
        s.inp_type_filter = Some(0x0032);
        s.jump_to_inp_record(rec_id);
        assert_eq!(s.selected_inp_id, Some(rec_id));
        assert_eq!(s.nav, NavSection::DbInp);
        assert!(
            s.inp_type_filter.is_none(),
            "jump_to_inp_record must clear conflicting inp_type_filter"
        );
    }

    #[test]
    fn open_hex_file_clamps_offset_within_file_size_and_step_without_file_is_noop() {
        let mut s = AppState::new(None);
        s.step_hex_offset(512);
        assert_eq!(s.hex_offset, 0);

        let path = std::env::temp_dir().join(format!("sony_hex_clamp_{}.bin", std::process::id()));
        std::fs::write(&path, vec![0xAAu8; 100]).unwrap();
        s.open_hex_file(path.clone(), "test.bin".into(), 999_999);
        let _ = std::fs::remove_file(&path);

        assert!(s.hex_offset < 100, "offset must clamp inside file size, got {}", s.hex_offset);
        assert!(
            s.hex_slice.as_ref().is_some_and(|hs| !hs.bytes.is_empty()),
            "clamped hex slice must be non-empty"
        );
    }

    #[test]
    fn lightbox_drag_started_at_zoom_1_does_not_jump_pan_if_zoomed_mid_drag() {
        let mut s = synthetic_app_state();
        assert!(s.select_by_stem("ISA07533"));
        s.set_nav(NavSection::Viewer);
        let mut rt = Runtime::new(s, views::root_view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let stage = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lightbox-stage"))
            .expect("missing lightbox-stage");
        let cx = stage.rect[0] + stage.rect[2] * 0.5;
        let cy = stage.rect[1] + stage.rect[3] * 0.5;

        // Start drag while zoomed out (zoom == 1.0), move past drag slop so Phase::Down fires at zoom == 1.0,
        // then zoom in mid-drag and continue moving.
        rt.pointer_down(cx, cy);
        rt.pointer_move(cx + 12.0, cy);
        rt.frame(1.0 / 60.0);
        rt.state.lightbox_zoom_by(2.5, None);
        rt.state.lightbox_set_pan(100.0, -50.0);
        rt.pointer_move(cx + 37.0, cy + 15.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(cx + 37.0, cy + 15.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.pan,
            (100.0, -50.0),
            "drag started at zoom 1.0 must not overwrite pan with unseeded data_xy"
        );
    }
}
