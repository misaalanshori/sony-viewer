use std::path::Path;

use crate::types::{SonyError, SonyTimestamp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexExtension {
    pub id1: u16,
    pub id2: u16,
    pub offset: usize,
    pub length: usize,
    pub magic: String,
    pub maker_id: Option<u16>,
    pub maker_model_code: Option<u16>,
    pub timestamp: Option<SonyTimestamp>,
    pub device_tag: Option<String>,
}

#[derive(Debug, Clone)]
pub struct IndexBdm {
    pub magic: String,
    pub indexes_start: u32,
    pub ext_data_start: u32,
    pub app_info_bytes: Vec<u8>,
    pub indexes_bytes: Vec<u8>,
    pub extensions: Vec<IndexExtension>,
    pub total_file_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct MovieObjBdm {
    pub magic: String,
    pub movie_objects_bytes: Vec<u8>,
    pub timestamp: Option<SonyTimestamp>,
    pub total_file_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct AvchdDatabase {
    pub index_bdm: Option<IndexBdm>,
    pub movie_obj_bdm: Option<MovieObjBdm>,
    pub clipinf_files: Vec<String>,
    pub playlist_files: Vec<String>,
    pub stream_files: Vec<String>,
}

impl IndexBdm {
    pub fn parse_bytes(data: &[u8]) -> Result<Self, SonyError> {
        if data.len() < 0x2c {
            return Err(SonyError::Truncated {
                offset: 0,
                expected: 0x2c,
                actual: data.len(),
            });
        }
        let magic = String::from_utf8_lossy(&data[0..8]).into_owned();
        if !magic.starts_with("INDX") {
            return Err(SonyError::InvalidFormat(format!(
                "unexpected INDEX.BDM magic: {magic:?}"
            )));
        }
        let indexes_start = read_u32_be(data, 8);
        let ext_data_start = read_u32_be(data, 12);
        let app_len = read_u32_be(data, 0x28) as usize;
        let app_end = (0x2c + app_len).min(data.len());
        let app_info_bytes = data[0x2c..app_end].to_vec();

        let indexes_bytes = if (indexes_start as usize) + 4 <= data.len() {
            let ilen = read_u32_be(data, indexes_start as usize) as usize;
            let start = indexes_start as usize + 4;
            let end = start.saturating_add(ilen).min(data.len());
            data[start..end].to_vec()
        } else {
            Vec::new()
        };

        let mut extensions = Vec::new();
        let ext_base = ext_data_start as usize;
        if ext_base != 0 && ext_base + 12 <= data.len() {
            let num_entries = data[ext_base + 11] as usize;
            for i in 0..num_entries {
                let eoff = ext_base + 12 + i * 12;
                if eoff + 12 > data.len() {
                    break;
                }
                let id1 = read_u16_be(data, eoff);
                let id2 = read_u16_be(data, eoff + 2);
                let start_off = read_u32_be(data, eoff + 4) as usize;
                let length = read_u32_be(data, eoff + 8) as usize;
                let sub_start = ext_base.saturating_add(start_off);
                let sub_end = sub_start.saturating_add(length).min(data.len());
                if sub_start >= sub_end {
                    continue;
                }
                let sub = &data[sub_start..sub_end];
                let ext_magic = String::from_utf8_lossy(&sub[..4.min(sub.len())]).into_owned();
                let mut maker_id = None;
                let mut maker_model_code = None;
                let mut timestamp = None;
                let mut device_tag = None;
                if ext_magic == "IDEX" && sub.len() >= 0x5c {
                    maker_id = Some(read_u16_be(sub, 0x2c));
                    maker_model_code = Some(read_u16_be(sub, 0x2e));
                    // Timezone + BCD datetime at offset 0x54
                    timestamp = SonyTimestamp::from_bcd_avchd(&sub[0x54..0x5c]);
                    // Trailing device tag (e.g., "DSLR-00002G_MC1")
                    if let Some(pos) = sub.windows(5).position(|w| w == b"DSLR-" || w == b"ILCE-" || w == b"SONY-") {
                        let tail = &sub[pos..];
                        let nul = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
                        device_tag = Some(String::from_utf8_lossy(&tail[..nul]).into_owned());
                    }
                }
                extensions.push(IndexExtension {
                    id1,
                    id2,
                    offset: sub_start,
                    length,
                    magic: ext_magic,
                    maker_id,
                    maker_model_code,
                    timestamp,
                    device_tag,
                });
            }
        }

        Ok(Self {
            magic,
            indexes_start,
            ext_data_start,
            app_info_bytes,
            indexes_bytes,
            extensions,
            total_file_bytes: data.len() as u64,
        })
    }
}

impl MovieObjBdm {
    pub fn parse_bytes(data: &[u8]) -> Result<Self, SonyError> {
        if data.len() < 0x2c {
            return Err(SonyError::Truncated {
                offset: 0,
                expected: 0x2c,
                actual: data.len(),
            });
        }
        let magic = String::from_utf8_lossy(&data[0..8]).into_owned();
        if !magic.starts_with("MOBJ") {
            return Err(SonyError::InvalidFormat(format!(
                "unexpected MOVIEOBJ.BDM magic: {magic:?}"
            )));
        }
        let mlen = read_u32_be(data, 0x28) as usize;
        let mend = (0x2c + mlen).min(data.len());
        let movie_objects_bytes = data[0x2c..mend].to_vec();
        let timestamp = if mend + 8 <= data.len() {
            SonyTimestamp::from_bcd_avchd(&data[mend..mend + 8])
        } else {
            None
        };
        Ok(Self {
            magic,
            movie_objects_bytes,
            timestamp,
            total_file_bytes: data.len() as u64,
        })
    }
}

impl AvchdDatabase {
    pub fn open(bdmv_dir: &Path) -> Result<Self, SonyError> {
        let index_path = bdmv_dir.join("INDEX.BDM");
        let index_bdm = if index_path.exists() {
            Some(IndexBdm::parse_bytes(&std::fs::read(index_path)?)?)
        } else {
            None
        };
        let mobj_path = bdmv_dir.join("MOVIEOBJ.BDM");
        let movie_obj_bdm = if mobj_path.exists() {
            Some(MovieObjBdm::parse_bytes(&std::fs::read(mobj_path)?)?)
        } else {
            None
        };
        Ok(Self {
            index_bdm,
            movie_obj_bdm,
            clipinf_files: list_files(&bdmv_dir.join("CLIPINF")),
            playlist_files: list_files(&bdmv_dir.join("PLAYLIST")),
            stream_files: list_files(&bdmv_dir.join("STREAM")),
        })
    }
}

fn list_files(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[inline]
fn read_u16_be(buf: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32_be(buf: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_bdm_magic() {
        let mut bad = vec![0u8; 64];
        bad[..8].copy_from_slice(b"BADMAGIC");
        assert!(matches!(
            IndexBdm::parse_bytes(&bad),
            Err(SonyError::InvalidFormat(_))
        ));
        assert!(matches!(
            MovieObjBdm::parse_bytes(&bad),
            Err(SonyError::InvalidFormat(_))
        ));
    }

    #[test]
    fn parses_real_card_avchd_bdmv() {
        let dir = Path::new(r"D:\PRIVATE\AVCHD\BDMV");
        if !dir.exists() {
            return;
        }
        let db = AvchdDatabase::open(dir).expect("parse AVCHD BDMV");
        let idx = db.index_bdm.as_ref().expect("INDEX.BDM");
        assert_eq!(idx.magic, "INDX0100");
        assert_eq!(idx.indexes_start, 0x4e);
        assert_eq!(idx.ext_data_start, 0x6c);
        assert_eq!(idx.extensions.len(), 1);
        let ext = &idx.extensions[0];
        assert_eq!(ext.magic, "IDEX");
        assert_eq!(ext.maker_id, Some(0x0108));
        assert_eq!(ext.maker_model_code, Some(0x3100));
        assert_eq!(
            ext.timestamp.unwrap().format_iso(),
            "2026-12-19 08:34:00 +07:00"
        );
        assert_eq!(ext.device_tag.as_deref(), Some("DSLR-00002G_MC1"));

        let mobj = db.movie_obj_bdm.as_ref().expect("MOVIEOBJ.BDM");
        assert_eq!(mobj.magic, "MOBJ0100");
        assert_eq!(
            mobj.timestamp.unwrap().format_iso(),
            "2026-12-19 08:34:00 +07:00"
        );
        assert!(db.clipinf_files.is_empty());
        assert!(db.playlist_files.is_empty());
        assert!(db.stream_files.is_empty());
    }
}
