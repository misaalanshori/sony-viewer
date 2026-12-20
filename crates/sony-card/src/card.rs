use std::path::{Path, PathBuf};

use crate::arw::ArwMetadata;
use crate::avchd::AvchdDatabase;
use crate::avf_inp::{AvfInpDatabase, FaceDetectionEntry};
use crate::avf_int::IntThumbnails;
use crate::avf_prv::PrvIndex;
use crate::m4root::M4RootDatabase;
use crate::mp4_meta::Mp4Metadata;
use crate::types::{HexSlice, MediaKind, OnDiskStatus, SonyError, SonyTimestamp};

#[derive(Debug, Clone)]
pub struct CardFileEntry {
    pub relative_path: String,
    pub full_path: PathBuf,
    pub category: String,
    pub extension: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageBucket {
    pub label: String,
    pub file_count: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct MediaAsset {
    pub id: String,
    pub display_index: Option<u32>,
    pub stem: String,
    pub kind: MediaKind,
    pub timestamp: SonyTimestamp,
    pub duration_ms: u32,
    pub inp_jpeg_id: Option<u32>,
    pub inp_raw_id: Option<u32>,
    pub inp_video_id: Option<u32>,
    pub prv_index: Option<usize>,
    pub jpeg_status: Option<OnDiskStatus>,
    pub raw_status: Option<OnDiskStatus>,
    pub video_status: Option<OnDiskStatus>,
    pub jpeg_db_path: Option<String>,
    pub jpeg_db_size: Option<u64>,
    pub raw_path: Option<PathBuf>,
    pub raw_db_size: Option<u64>,
    pub raw_disk_size: Option<u64>,
    pub video_path: Option<PathBuf>,
    pub video_thumb_path: Option<PathBuf>,
    pub video_xml_path: Option<PathBuf>,
    pub video_db_size: Option<u64>,
    pub video_disk_size: Option<u64>,
    pub umid: Option<String>,
    pub metadata_record_id: Option<u32>,
    pub face_timescale: u32,
    pub faces: Vec<FaceDetectionEntry>,
    pub arw_meta: Option<ArwMetadata>,
    pub mp4_meta: Option<Mp4Metadata>,
}

impl MediaAsset {
    pub fn primary_path(&self) -> Option<&Path> {
        self.raw_path
            .as_deref()
            .or(self.video_path.as_deref())
    }

    pub fn has_deleted_jpg(&self) -> bool {
        self.jpeg_status == Some(OnDiskStatus::Missing)
    }

    pub fn has_faces(&self) -> bool {
        !self.faces.is_empty()
    }

    pub fn display_size(&self) -> u64 {
        self.raw_disk_size
            .or(self.video_disk_size)
            .or(self.raw_db_size)
            .or(self.video_db_size)
            .or(self.jpeg_db_size)
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityReport {
    pub total_assets: usize,
    pub still_count: usize,
    pub video_count: usize,
    pub deleted_jpg_count: usize,
    pub present_arw_count: usize,
    pub missing_arw_count: usize,
    pub present_mp4_count: usize,
    pub missing_mp4_count: usize,
    pub orphan_disk_files: Vec<String>,
    pub inp_bnp_parity: Option<bool>,
    pub uuid_inp_prv_match: Option<bool>,
    pub umid_all_match: Option<bool>,
    pub face_tagged_assets: usize,
    pub total_face_boxes: usize,
    pub shadow_db_count: usize,
}

#[derive(Debug, Clone)]
pub struct SonyCard {
    pub root: PathBuf,
    pub avf_inp: Option<AvfInpDatabase>,
    pub avf_prv: Option<PrvIndex>,
    pub avf_int: Option<IntThumbnails>,
    pub m4root: Option<M4RootDatabase>,
    pub avchd: Option<AvchdDatabase>,
    pub assets: Vec<MediaAsset>,
    pub files: Vec<CardFileEntry>,
    pub storage_buckets: Vec<StorageBucket>,
    pub total_bytes: u64,
    pub integrity: IntegrityReport,
}

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use crate::avf_inp::{BitmapRecord, InpRecordBody};

impl SonyCard {
    pub fn open(root: &Path) -> Result<Self, SonyError> {
        let meta = std::fs::metadata(root)?;
        if !meta.is_dir() {
            return Err(SonyError::InvalidFormat(format!(
                "{} is not a directory",
                root.display()
            )));
        }
        let avf_dir = root.join("AVF_INFO");
        let inp_path = avf_dir.join("AVIN0001.INP");
        let bnp_path = avf_dir.join("AVIN0001.BNP");
        let avf_inp = if inp_path.exists() {
            Some(AvfInpDatabase::open_pair(
                &inp_path,
                bnp_path.exists().then_some(bnp_path.as_path()),
            )?)
        } else {
            None
        };

        let prv_path = avf_dir.join("PRV00001.BIN");
        let avf_prv = if prv_path.exists() {
            Some(PrvIndex::open(&prv_path)?)
        } else {
            None
        };

        let int_path = avf_dir.join("AVIN0001.INT");
        let avf_int = if int_path.exists() {
            let (tw, th, sb, bmp_id) = avf_inp
                .as_ref()
                .and_then(|db| db.header.thumbnail_file.as_ref())
                .map(|t| (t.width, t.height, t.slot_bytes, Some(t.bitmap_record_id)))
                .unwrap_or((160, 120, 12288, None));
            let bmp: Option<&BitmapRecord> = bmp_id.and_then(|id| {
                avf_inp.as_ref()?.records.get(&id).and_then(|r| match &r.body {
                    InpRecordBody::Bitmap(b) => Some(b),
                    _ => None,
                })
            });
            Some(IntThumbnails::open(&int_path, tw, th, sb, bmp)?)
        } else {
            None
        };

        let m4root_dir = root.join("PRIVATE").join("M4ROOT");
        let m4root = if m4root_dir.exists() {
            Some(M4RootDatabase::open(&m4root_dir)?)
        } else {
            None
        };

        let bdmv_dir = root.join("PRIVATE").join("AVCHD").join("BDMV");
        let avchd = if bdmv_dir.exists() {
            Some(AvchdDatabase::open(&bdmv_dir)?)
        } else {
            None
        };

        // Inventory all files on card (skip System Volume Information errors gracefully).
        let mut files = Vec::new();
        collect_files(root, root, &mut files);
        files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

        let mut bucket_map: BTreeMap<String, (usize, u64)> = BTreeMap::new();
        let mut total_bytes = 0u64;
        for f in &files {
            total_bytes += f.size;
            let e = bucket_map.entry(f.category.clone()).or_insert((0, 0));
            e.0 += 1;
            e.1 += f.size;
        }
        let storage_buckets: Vec<StorageBucket> = bucket_map
            .into_iter()
            .map(|(label, (file_count, bytes))| StorageBucket {
                label,
                file_count,
                bytes,
            })
            .collect();

        // Build lookup from PRV display index -> INP record ID and vice versa.
        let mut prv_by_inp: BTreeMap<u32, (usize, u32)> = BTreeMap::new();
        if let Some(prv) = &avf_prv {
            for e in &prv.primary_entries {
                prv_by_inp.insert(e.inp_record_id, (e.index, e.display_index));
            }
        }

        // Reconcile media assets from INP database.
        let mut referenced_disk_paths: BTreeSet<String> = BTreeSet::new();
        let mut assets: Vec<MediaAsset> = Vec::new();
        let mut seen_stems: BTreeMap<String, usize> = BTreeMap::new();

        if let Some(inp) = &avf_inp {
            for (rec, media) in inp.media_records() {
                let root_name = inp.root_dir_name(media.root_dir_id).unwrap_or("");
                let sub_rel = media.relative_path.replace('/', "\\");
                let full_rel = if root_name.is_empty() {
                    sub_rel
                } else if root_name.eq_ignore_ascii_case("M4ROOT")
                    && !root.join("M4ROOT").exists()
                    && root.join("PRIVATE").join("M4ROOT").exists()
                {
                    format!("PRIVATE\\M4ROOT\\{sub_rel}")
                } else if root_name.eq_ignore_ascii_case("AVCHD")
                    && !root.join("AVCHD").exists()
                    && root.join("PRIVATE").join("AVCHD").exists()
                {
                    format!("PRIVATE\\AVCHD\\{sub_rel}")
                } else {
                    format!("{root_name}\\{sub_rel}")
                };
                let disk_path = root.join(&full_rel);
                let disk_meta = std::fs::metadata(&disk_path).ok();
                let disk_exists = disk_meta.is_some();
                let disk_size = disk_meta.map(|m| m.len());
                if disk_exists {
                    referenced_disk_paths.insert(full_rel.to_ascii_uppercase());
                }

                let ext = Path::new(&media.relative_path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let stem = Path::new(&media.relative_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&media.relative_path)
                    .to_string();
                let tz = media
                    .timezone_offset_min
                    .or(inp.header.timezone_offset_min)
                    .unwrap_or(0);
                let ts = SonyTimestamp::from_avf_epoch_1972(media.capture_local_raw, Some(tz));

                // Pull 0x0032 face metadata if referenced.
                let (face_timescale, faces) = media
                    .metadata_record_id
                    .and_then(|mid| inp.records.get(&mid))
                    .and_then(|r| match &r.body {
                        InpRecordBody::SceneMetadata(sm) => Some((sm.timescale, sm.faces.clone())),
                        _ => None,
                    })
                    .unwrap_or((0, Vec::new()));

                let umid_hex = media
                    .umid
                    .map(|u| u.iter().map(|b| format!("{b:02X}")).collect::<String>());

                let prv_info = prv_by_inp.get(&rec.id).copied();

                if ext == "MP4" || ext == "MTS" {
                    let kind = if ext == "MP4" {
                        MediaKind::VideoMp4
                    } else {
                        MediaKind::VideoMts
                    };
                    let mut thumb_path = None;
                    let mut xml_path = None;
                    if let Some(m4) = &m4root {
                        let tcand = m4root_dir.join("THMBNL").join(format!("{stem}T01.JPG"));
                        if tcand.exists() {
                            thumb_path = Some(tcand);
                        }
                        if let Some(sc) = m4.sidecars.iter().find(|s| {
                            s.filename
                                .to_ascii_uppercase()
                                .starts_with(&stem.to_ascii_uppercase())
                        }) {
                            xml_path = Some(sc.path.clone());
                        }
                    }
                    let mp4_meta = if ext == "MP4" && disk_exists {
                        Mp4Metadata::open(&disk_path).ok()
                    } else {
                        None
                    };
                    assets.push(MediaAsset {
                        id: format!("video-{stem}-{}", rec.id),
                        display_index: prv_info.map(|p| p.1),
                        stem,
                        kind,
                        timestamp: ts,
                        duration_ms: media.duration_ms,
                        inp_jpeg_id: None,
                        inp_raw_id: None,
                        inp_video_id: Some(rec.id),
                        prv_index: prv_info.map(|p| p.0),
                        jpeg_status: None,
                        raw_status: None,
                        video_status: Some(if disk_exists {
                            OnDiskStatus::Present
                        } else {
                            OnDiskStatus::Missing
                        }),
                        jpeg_db_path: None,
                        jpeg_db_size: None,
                        raw_path: None,
                        raw_db_size: None,
                        raw_disk_size: None,
                        video_path: disk_exists.then_some(disk_path),
                        video_thumb_path: thumb_path,
                        video_xml_path: xml_path,
                        video_db_size: Some(media.file_size),
                        video_disk_size: disk_size,
                        umid: umid_hex,
                        metadata_record_id: media.metadata_record_id,
                        face_timescale,
                        faces,
                        arw_meta: None,
                        mp4_meta,
                    });
                } else {
                    // Still asset: pair JPG and ARW sharing the same stem (e.g. ISA07532).
                    let key = format!("{root_name}/{stem}").to_ascii_uppercase();
                    if let Some(&idx) = seen_stems.get(&key) {
                        let a = &mut assets[idx];
                        if ext == "JPG" || ext == "JPEG" {
                            a.inp_jpeg_id = Some(rec.id);
                            a.jpeg_db_path = Some(full_rel);
                            a.jpeg_db_size = Some(media.file_size);
                            a.jpeg_status = Some(if disk_exists {
                                OnDiskStatus::Present
                            } else {
                                OnDiskStatus::Missing
                            });
                        } else if ext == "ARW" {
                            a.inp_raw_id = Some(rec.id);
                            a.raw_db_size = Some(media.file_size);
                            a.raw_disk_size = disk_size;
                            a.raw_status = Some(if disk_exists {
                                OnDiskStatus::Present
                            } else {
                                OnDiskStatus::Missing
                            });
                            if disk_exists {
                                a.raw_path = Some(disk_path);
                                a.kind = MediaKind::RawArw;
                            }
                        }
                        if a.display_index.is_none() {
                            a.display_index = prv_info.map(|p| p.1);
                            a.prv_index = prv_info.map(|p| p.0);
                        }
                        if a.faces.is_empty() && !faces.is_empty() {
                            a.face_timescale = face_timescale;
                            a.faces = faces;
                            a.metadata_record_id = media.metadata_record_id;
                        }
                    } else {
                        let idx = assets.len();
                        seen_stems.insert(key, idx);
                        let is_jpg = ext == "JPG" || ext == "JPEG";
                        let is_arw = ext == "ARW";
                        assets.push(MediaAsset {
                            id: format!("still-{stem}"),
                            display_index: prv_info.map(|p| p.1),
                            stem,
                            kind: if is_arw {
                                MediaKind::RawArw
                            } else if is_jpg {
                                MediaKind::Jpeg
                            } else {
                                MediaKind::Unknown
                            },
                            timestamp: ts,
                            duration_ms: 0,
                            inp_jpeg_id: is_jpg.then_some(rec.id),
                            inp_raw_id: is_arw.then_some(rec.id),
                            inp_video_id: None,
                            prv_index: prv_info.map(|p| p.0),
                            jpeg_status: is_jpg.then_some(if disk_exists {
                                OnDiskStatus::Present
                            } else {
                                OnDiskStatus::Missing
                            }),
                            raw_status: is_arw.then_some(if disk_exists {
                                OnDiskStatus::Present
                            } else {
                                OnDiskStatus::Missing
                            }),
                            video_status: None,
                            jpeg_db_path: is_jpg.then_some(full_rel),
                            jpeg_db_size: is_jpg.then_some(media.file_size),
                            raw_path: (is_arw && disk_exists).then_some(disk_path),
                            raw_db_size: is_arw.then_some(media.file_size),
                            raw_disk_size: is_arw.then_some(disk_size).flatten(),
                            video_path: None,
                            video_thumb_path: None,
                            video_xml_path: None,
                            video_db_size: None,
                            video_disk_size: None,
                            umid: None,
                            metadata_record_id: media.metadata_record_id,
                            face_timescale,
                            faces,
                            arw_meta: None,
                            mp4_meta: None,
                        });
                    }
                }
            }
        }

        // Detect orphan media files on disk under DCIM or M4ROOT/CLIP not referenced by INP.
        let mut orphan_disk_files = Vec::new();
        for f in &files {
            let upper_rel = f.relative_path.to_ascii_uppercase();
            let is_media_ext = matches!(f.extension.as_str(), "ARW" | "JPG" | "JPEG" | "MP4" | "MTS");
            let is_dcim_or_clip =
                upper_rel.starts_with("DCIM\\") || upper_rel.starts_with("PRIVATE\\M4ROOT\\CLIP\\");
            if is_media_ext && is_dcim_or_clip && !referenced_disk_paths.contains(&upper_rel) {
                orphan_disk_files.push(f.relative_path.clone());
            }
        }

        // Sort assets by PRV display_index if available, else timestamp + stem.
        assets.sort_by(|a, b| {
            a.display_index
                .unwrap_or(u32::MAX)
                .cmp(&b.display_index.unwrap_or(u32::MAX))
                .then_with(|| a.timestamp.cmp(&b.timestamp))
                .then_with(|| a.stem.cmp(&b.stem))
        });

        // Compute integrity report.
        let still_count = assets
            .iter()
            .filter(|a| !matches!(a.kind, MediaKind::VideoMp4 | MediaKind::VideoMts))
            .count();
        let video_count = assets.len() - still_count;
        let deleted_jpg_count = assets
            .iter()
            .filter(|a| a.jpeg_status == Some(OnDiskStatus::Missing))
            .count();
        let present_arw_count = assets
            .iter()
            .filter(|a| a.raw_status == Some(OnDiskStatus::Present))
            .count();
        let missing_arw_count = assets
            .iter()
            .filter(|a| a.raw_status == Some(OnDiskStatus::Missing))
            .count();
        let present_mp4_count = assets
            .iter()
            .filter(|a| a.video_status == Some(OnDiskStatus::Present))
            .count();
        let missing_mp4_count = assets
            .iter()
            .filter(|a| a.video_status == Some(OnDiskStatus::Missing))
            .count();
        let inp_bnp_parity = avf_inp.as_ref().and_then(|d| d.bnp_matches);
        let uuid_inp_prv_match = match (
            avf_inp.as_ref().and_then(|d| d.header.uuid),
            avf_prv.as_ref().map(|p| p.header.db_uuid),
        ) {
            (Some(a), Some(b)) => Some(a == b),
            _ => None,
        };

        let mut umids = Vec::new();
        for a in &assets {
            if let Some(u) = &a.umid {
                umids.push(u.to_ascii_uppercase());
            }
            if let Some(m) = &a.mp4_meta
                && let Some(nrtm) = &m.embedded_nrtm
            {
                umids.push(nrtm.umid_ref.to_ascii_uppercase());
            }
        }
        if let Some(m4) = &m4root {
            if let Some(mp) = &m4.media_profile {
                for mat in &mp.materials {
                    umids.push(mat.umid.to_ascii_uppercase());
                }
            }
            for sc in &m4.sidecars {
                umids.push(sc.meta.umid_ref.to_ascii_uppercase());
            }
        }
        let umid_all_match = if umids.len() >= 2 {
            let first = &umids[0];
            Some(umids.iter().all(|u| u == first))
        } else {
            None
        };

        let face_tagged_assets = assets.iter().filter(|a| a.has_faces()).count();
        let total_face_boxes = assets.iter().map(|a| a.faces.len()).sum();
        let shadow_db_count = avf_inp
            .as_ref()
            .map(|d| d.shadow_regions.len())
            .unwrap_or(0);

        let integrity = IntegrityReport {
            total_assets: assets.len(),
            still_count,
            video_count,
            deleted_jpg_count,
            present_arw_count,
            missing_arw_count,
            present_mp4_count,
            missing_mp4_count,
            orphan_disk_files,
            inp_bnp_parity,
            uuid_inp_prv_match,
            umid_all_match,
            face_tagged_assets,
            total_face_boxes,
            shadow_db_count,
        };

        Ok(Self {
            root: root.to_path_buf(),
            avf_inp,
            avf_prv,
            avf_int,
            m4root,
            avchd,
            assets,
            files,
            storage_buckets,
            total_bytes,
            integrity,
        })
    }

    pub fn read_hex_slice(
        path: &Path,
        relative_label: &str,
        offset: u64,
        length: usize,
    ) -> Result<HexSlice, SonyError> {
        let mut f = File::open(path)?;
        let total_size = f.seek(SeekFrom::End(0))?;
        let capped_len = length.min(16 * 1024);
        let mut bytes = Vec::new();
        if offset < total_size && capped_len > 0 {
            let to_read = (total_size - offset).min(capped_len as u64) as usize;
            f.seek(SeekFrom::Start(offset))?;
            bytes.resize(to_read, 0u8);
            f.read_exact(&mut bytes)?;
        }
        Ok(HexSlice {
            path: relative_label.to_string(),
            total_size,
            offset,
            bytes,
        })
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<CardFileEntry>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.filter_map(|e| e.ok()) {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("System Volume Information") {
            continue;
        }
        if p.is_dir() {
            collect_files(root, &p, out);
        } else if p.is_file() {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('/', "\\");
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            let category = if rel.to_ascii_uppercase().starts_with("AVF_INFO\\") {
                "AVF_INFO (Sony DB)".into()
            } else if rel.to_ascii_uppercase().starts_with("DCIM\\") {
                if ext == "ARW" {
                    "DCIM RAW (.ARW)".into()
                } else {
                    "DCIM Other".into()
                }
            } else if rel.to_ascii_uppercase().starts_with("PRIVATE\\M4ROOT\\") {
                "M4ROOT (XAVC S)".into()
            } else if rel.to_ascii_uppercase().starts_with("PRIVATE\\AVCHD\\") {
                "AVCHD (BDMV)".into()
            } else {
                "Other".into()
            };
            out.push(CardFileEntry {
                relative_path: rel,
                full_path: p,
                category,
                extension: ext,
                size,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_nonexistent_and_non_directory_root() {
        let missing = std::env::temp_dir().join("sony_card_definitely_missing_dir_xyz");
        assert!(SonyCard::open(&missing).is_err());

        let file_path = std::env::temp_dir().join(format!(
            "sony_card_not_a_dir_{}.tmp",
            std::process::id()
        ));
        std::fs::write(&file_path, b"not a directory").unwrap();
        let res = SonyCard::open(&file_path);
        let _ = std::fs::remove_file(&file_path);
        assert!(res.is_err());
    }

    #[test]
    fn opens_synthetic_card_and_reports_deleted_jpg_and_orphan() {
        let tmp = std::env::temp_dir().join(format!(
            "sony_card_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dcim = tmp.join("DCIM").join("100MSDCF");
        std::fs::create_dir_all(&dcim).unwrap();
        std::fs::write(dcim.join("ORPHAN01.ARW"), b"dummy").unwrap();

        let card = SonyCard::open(&tmp).expect("open minimal card");
        assert_eq!(card.integrity.orphan_disk_files.len(), 1);
        assert!(card.integrity.orphan_disk_files[0].contains("ORPHAN01.ARW"));

        let slice = SonyCard::read_hex_slice(&dcim.join("ORPHAN01.ARW"), "ORPHAN01.ARW", 1, 3)
            .expect("read hex slice");
        assert_eq!(slice.bytes, b"umm");
        assert_eq!(slice.total_size, 5);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn opens_real_card_d_and_reconciles_all_databases() {
        let root = Path::new(r"D:\");
        if !root.join("AVF_INFO").exists() {
            return;
        }
        let card = SonyCard::open(root).expect("open D:\\ Sony card");
        assert_eq!(card.assets.len(), 170);
        assert_eq!(card.integrity.still_count, 169);
        assert_eq!(card.integrity.video_count, 1);
        assert_eq!(card.integrity.deleted_jpg_count, 169);
        assert_eq!(card.integrity.present_arw_count, 169);
        assert_eq!(card.integrity.missing_arw_count, 0);
        assert_eq!(card.integrity.present_mp4_count, 1);
        assert_eq!(card.integrity.missing_mp4_count, 0);
        assert_eq!(card.integrity.inp_bnp_parity, Some(true));
        assert_eq!(card.integrity.uuid_inp_prv_match, Some(true));
        assert_eq!(card.integrity.umid_all_match, Some(true));
        assert!(card.integrity.orphan_disk_files.is_empty());
        assert_eq!(card.integrity.shadow_db_count, 1);
        // 32 unique stills with face metadata + 1 video (76 face samples) = 33 assets, 131 boxes.
        assert_eq!(card.integrity.face_tagged_assets, 33);
        assert_eq!(card.integrity.total_face_boxes, 131);

        let first = card
            .assets
            .iter()
            .find(|a| a.stem == "ISA07532")
            .expect("ISA07532 asset");
        assert_eq!(first.jpeg_status, Some(OnDiskStatus::Missing));
        assert_eq!(first.raw_status, Some(OnDiskStatus::Present));
        assert!(first.inp_jpeg_id.is_some());
        assert!(first.inp_raw_id.is_some());

        let video = card
            .assets
            .iter()
            .find(|a| a.kind == MediaKind::VideoMp4)
            .expect("video asset");
        assert_eq!(video.stem, "C0001");
        assert_eq!(video.video_status, Some(OnDiskStatus::Present));
        assert!(video.video_thumb_path.as_ref().is_some_and(|p| p.exists()));
        assert!(video.video_xml_path.as_ref().is_some_and(|p| p.exists()));
        assert!(video.mp4_meta.is_some());
        assert_eq!(video.faces.len(), 76);
    }
}
