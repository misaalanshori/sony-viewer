use std::path::{Path, PathBuf};

use crate::types::SonyError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelevantInfo {
    pub uri: String,
    pub info_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaMaterial {
    pub uri: String,
    pub media_type: String,
    pub video_type: String,
    pub audio_type: String,
    pub fps: String,
    pub dur: u32,
    pub channels: u32,
    pub aspect_ratio: String,
    pub offset: u32,
    pub umid: String,
    pub relevant_info: Vec<RelevantInfo>,
}

#[derive(Debug, Clone)]
pub struct MediaProfile {
    pub created_at: String,
    pub version: String,
    pub system_id: String,
    pub system_kind: String,
    pub master_version: String,
    pub media_id: String,
    pub media_kind: String,
    pub media_name: String,
    pub materials: Vec<MediaMaterial>,
    pub raw_xml: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LtcChangeEntry {
    pub frame_count: u32,
    pub value: String,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct NonRealTimeMeta {
    pub last_update: String,
    pub umid_ref: String,
    pub duration_frames: u32,
    pub tc_fps: String,
    pub half_step: bool,
    pub ltc_changes: Vec<LtcChangeEntry>,
    pub creation_date: String,
    pub video_rec_port: String,
    pub video_codec: String,
    pub capture_fps: String,
    pub format_fps: String,
    pub width: u32,
    pub height: u32,
    pub aspect_ratio: String,
    pub audio_channels: u32,
    pub audio_codec: String,
    pub manufacturer: String,
    pub model_name: String,
    pub serial_no: String,
    pub recording_mode: String,
    pub cache_rec: bool,
    pub acquisition_items: Vec<(String, String)>,
    pub raw_xml: String,
}

#[derive(Debug, Clone)]
pub struct M4RootClipSidecar {
    pub filename: String,
    pub path: PathBuf,
    pub meta: NonRealTimeMeta,
}

#[derive(Debug, Clone)]
pub struct M4RootDatabase {
    pub media_profile: Option<MediaProfile>,
    pub status_bin: Option<Vec<u8>>,
    pub sidecars: Vec<M4RootClipSidecar>,
    pub thumbnail_files: Vec<PathBuf>,
    pub clip_files: Vec<PathBuf>,
}

impl MediaProfile {
    pub fn parse_xml(xml: &str) -> Result<Self, SonyError> {
        let doc = roxmltree::Document::parse(xml)
            .map_err(|e| SonyError::Xml(format!("MEDIAPRO.XML: {e}")))?;
        let root = doc.root_element();
        let created_at = attr(&root, "createdAt");
        let version = attr(&root, "version");
        let mut system_id = String::new();
        let mut system_kind = String::new();
        let mut master_version = String::new();
        let mut media_id = String::new();
        let mut media_kind = String::new();
        let mut media_name = String::new();
        let mut materials = Vec::new();

        for node in doc.descendants().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "System" => {
                    system_id = attr(&node, "systemId");
                    system_kind = attr(&node, "systemKind");
                    master_version = attr(&node, "masterVersion");
                }
                "Attached" => {
                    media_id = attr(&node, "mediaId");
                    media_kind = attr(&node, "mediaKind");
                    media_name = attr(&node, "mediaName");
                }
                "Material" => {
                    let relevant_info = node
                        .children()
                        .filter(|c| c.is_element() && c.tag_name().name() == "RelevantInfo")
                        .map(|c| RelevantInfo {
                            uri: attr(&c, "uri"),
                            info_type: attr(&c, "type"),
                        })
                        .collect();
                    materials.push(MediaMaterial {
                        uri: attr(&node, "uri"),
                        media_type: attr(&node, "type"),
                        video_type: attr(&node, "videoType"),
                        audio_type: attr(&node, "audioType"),
                        fps: attr(&node, "fps"),
                        dur: attr(&node, "dur").parse().unwrap_or(0),
                        channels: attr(&node, "ch").parse().unwrap_or(0),
                        aspect_ratio: attr(&node, "aspectRatio"),
                        offset: attr(&node, "offset").parse().unwrap_or(0),
                        umid: attr(&node, "umid"),
                        relevant_info,
                    });
                }
                _ => {}
            }
        }

        Ok(Self {
            created_at,
            version,
            system_id,
            system_kind,
            master_version,
            media_id,
            media_kind,
            media_name,
            materials,
            raw_xml: xml.to_string(),
        })
    }
}

impl NonRealTimeMeta {
    pub fn parse_xml(xml: &str) -> Result<Self, SonyError> {
        let doc = roxmltree::Document::parse(xml)
            .map_err(|e| SonyError::Xml(format!("NonRealTimeMeta: {e}")))?;
        let root = doc.root_element();
        let last_update = attr(&root, "lastUpdate");
        let mut umid_ref = String::new();
        let mut duration_frames = 0u32;
        let mut tc_fps = String::new();
        let mut half_step = false;
        let mut ltc_changes = Vec::new();
        let mut creation_date = String::new();
        let mut video_rec_port = String::new();
        let mut video_codec = String::new();
        let mut capture_fps = String::new();
        let mut format_fps = String::new();
        let mut width = 0u32;
        let mut height = 0u32;
        let mut aspect_ratio = String::new();
        let mut audio_channels = 0u32;
        let mut audio_codec = String::new();
        let mut manufacturer = String::new();
        let mut model_name = String::new();
        let mut serial_no = String::new();
        let mut recording_mode = String::new();
        let mut cache_rec = false;
        let mut acquisition_items = Vec::new();

        for node in doc.descendants().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "TargetMaterial" => umid_ref = attr(&node, "umidRef"),
                "Duration" => duration_frames = attr(&node, "value").parse().unwrap_or(0),
                "LtcChangeTable" => {
                    tc_fps = attr(&node, "tcFps");
                    half_step = attr(&node, "halfStep") == "true";
                }
                "LtcChange" => {
                    ltc_changes.push(LtcChangeEntry {
                        frame_count: attr(&node, "frameCount").parse().unwrap_or(0),
                        value: attr(&node, "value"),
                        status: attr(&node, "status"),
                    });
                }
                "CreationDate" => creation_date = attr(&node, "value"),
                "VideoRecPort" => video_rec_port = attr(&node, "port"),
                "VideoFrame" => {
                    video_codec = attr(&node, "videoCodec");
                    capture_fps = attr(&node, "captureFps");
                    format_fps = attr(&node, "formatFps");
                }
                "VideoLayout" => {
                    width = attr(&node, "pixel").parse().unwrap_or(0);
                    height = attr(&node, "numOfVerticalLine").parse().unwrap_or(0);
                    aspect_ratio = attr(&node, "aspectRatio");
                }
                "AudioFormat" => audio_channels = attr(&node, "numOfChannel").parse().unwrap_or(0),
                "AudioRecPort" if audio_codec.is_empty() => {
                    audio_codec = attr(&node, "audioCodec");
                }
                "Device" => {
                    manufacturer = attr(&node, "manufacturer");
                    model_name = attr(&node, "modelName");
                    serial_no = attr(&node, "serialNo");
                }
                "RecordingMode" => {
                    recording_mode = attr(&node, "type");
                    cache_rec = attr(&node, "cacheRec") == "true";
                }
                "Item" => {
                    let name = attr(&node, "name");
                    let value = attr(&node, "value");
                    if !name.is_empty() {
                        acquisition_items.push((name, value));
                    }
                }
                _ => {}
            }
        }

        Ok(Self {
            last_update,
            umid_ref,
            duration_frames,
            tc_fps,
            half_step,
            ltc_changes,
            creation_date,
            video_rec_port,
            video_codec,
            capture_fps,
            format_fps,
            width,
            height,
            aspect_ratio,
            audio_channels,
            audio_codec,
            manufacturer,
            model_name,
            serial_no,
            recording_mode,
            cache_rec,
            acquisition_items,
            raw_xml: xml.to_string(),
        })
    }
}

impl M4RootDatabase {
    pub fn open(m4root_dir: &Path) -> Result<Self, SonyError> {
        let mediapro_path = m4root_dir.join("MEDIAPRO.XML");
        let media_profile = if mediapro_path.exists() {
            let xml = std::fs::read_to_string(mediapro_path)?;
            Some(MediaProfile::parse_xml(&xml)?)
        } else {
            None
        };

        let status_path = m4root_dir.join("STATUS.BIN");
        let status_bin = if status_path.exists() {
            Some(std::fs::read(status_path)?)
        } else {
            None
        };

        let mut sidecars = Vec::new();
        let mut clip_files = Vec::new();
        let clip_dir = m4root_dir.join("CLIP");
        if let Ok(rd) = std::fs::read_dir(&clip_dir) {
            let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let upper = name.to_ascii_uppercase();
                if upper.ends_with(".XML") {
                    if let Ok(xml) = std::fs::read_to_string(&p)
                        && let Ok(meta) = NonRealTimeMeta::parse_xml(&xml)
                    {
                        sidecars.push(M4RootClipSidecar {
                            filename: name,
                            path: p,
                            meta,
                        });
                    }
                } else if upper.ends_with(".MP4") {
                    clip_files.push(p);
                }
            }
        }

        let mut thumbnail_files = Vec::new();
        let thm_dir = m4root_dir.join("THMBNL");
        if let Ok(rd) = std::fs::read_dir(&thm_dir) {
            let mut entries: Vec<_> = rd
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            entries.sort();
            thumbnail_files = entries;
        }

        Ok(Self {
            media_profile,
            status_bin,
            sidecars,
            thumbnail_files,
            clip_files,
        })
    }
}

fn attr(node: &roxmltree::Node<'_, '_>, name: &str) -> String {
    node.attribute(name).unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_xml() {
        assert!(matches!(
            MediaProfile::parse_xml("<MediaProfile>"),
            Err(SonyError::Xml(_))
        ));
        assert!(matches!(
            NonRealTimeMeta::parse_xml("<NonRealTimeMeta>"),
            Err(SonyError::Xml(_))
        ));
    }

    #[test]
    fn parses_real_card_m4root() {
        let dir = Path::new(r"D:\PRIVATE\M4ROOT");
        if !dir.exists() {
            return;
        }
        let db = M4RootDatabase::open(dir).expect("parse M4ROOT");
        let mp = db.media_profile.as_ref().expect("MEDIAPRO.XML");
        assert_eq!(mp.version, "2.10");
        assert_eq!(mp.system_kind, "ILCE-6400");
        assert_eq!(mp.system_id, "D44DA4FFFEB1AC39");
        assert_eq!(mp.master_version, "XAVC-M4@1.10.00");
        assert_eq!(mp.materials.len(), 1);
        let mat = &mp.materials[0];
        assert_eq!(mat.uri, "./CLIP/C0001.MP4");
        assert_eq!(mat.video_type, "AVC_1920_1080_HP@L42");
        assert_eq!(mat.audio_type, "LPCM16");
        assert_eq!(mat.fps, "59.94p");
        assert_eq!(mat.dur, 1920);
        assert_eq!(mat.channels, 2);
        assert_eq!(mat.relevant_info.len(), 2);

        assert_eq!(
            db.status_bin.as_deref(),
            Some(&[0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00][..])
        );
        assert_eq!(db.sidecars.len(), 1);
        let nrtm = &db.sidecars[0].meta;
        assert_eq!(nrtm.duration_frames, 1920);
        assert_eq!(nrtm.umid_ref, mat.umid);
        assert_eq!(nrtm.tc_fps, "30");
        assert!(nrtm.half_step);
        assert_eq!(nrtm.ltc_changes.len(), 2);
        assert_eq!(nrtm.width, 1920);
        assert_eq!(nrtm.height, 1080);
        assert_eq!(nrtm.model_name, "ILCE-6400");
        assert!(
            nrtm.acquisition_items
                .iter()
                .any(|(k, v)| k == "CaptureGammaEquation" && v == "rec709-xvycc")
        );
        assert_eq!(db.thumbnail_files.len(), 1);
        assert_eq!(db.clip_files.len(), 1);
    }
}
