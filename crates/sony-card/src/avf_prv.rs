use std::path::Path;

use crate::types::{SonyError, SonyTimestamp, Uuid16};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrvCategorySummary {
    pub timezone_offset_min: i16,
    pub timestamp: SonyTimestamp,
    pub count: u32,
    pub folder_inp_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrvHeader {
    pub total_display_items: u32,
    pub db_uuid: Uuid16,
    pub last_update_utc: SonyTimestamp,
    pub still_summary: PrvCategorySummary,
    pub video_summary: PrvCategorySummary,
    pub overall_timestamp: SonyTimestamp,
    pub overall_still_count: u32,
    pub overall_video_count: u32,
    pub next_display_index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrvItemKind {
    Still,
    Video,
    Other(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrvPrimaryEntry {
    pub index: usize,
    pub media_key: u32,
    pub kind_flags: u32,
    pub kind: PrvItemKind,
    pub capture_local: SonyTimestamp,
    pub capture_local_raw: u32,
    pub inp_record_id: u32,
    pub display_index: u32,
    pub flags: u16,
    pub timezone_offset_min: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrvLookupEntry {
    pub index: usize,
    pub key: u32,
    pub flags_or_parent: u32,
    pub inp_record_id: u32,
}

#[derive(Debug, Clone)]
pub struct PrvIndex {
    pub header: PrvHeader,
    pub primary_entries: Vec<PrvPrimaryEntry>,
    pub lookup_entries: Vec<PrvLookupEntry>,
    pub total_file_bytes: u64,
}

impl PrvIndex {
    pub fn parse_bytes(data: &[u8]) -> Result<Self, SonyError> {
        if data.len() < 0x200 {
            return Err(SonyError::Truncated {
                offset: 0,
                expected: 0x200,
                actual: data.len(),
            });
        }
        let total_display_items = read_u32_le(data, 0);
        let mut uuid_bytes = [0u8; 16];
        uuid_bytes.copy_from_slice(&data[4..20]);
        let last_update_utc = SonyTimestamp {
            year: read_u16_le(data, 0x16),
            month: data[0x18],
            day: data[0x19],
            hour: data[0x1a],
            minute: data[0x1b],
            second: 0,
            tz_offset_min: Some(0),
        };

        let still_tz = read_i16_le(data, 0x28);
        let still_folder = read_u32_le(data, 0xdc);
        let still_summary = PrvCategorySummary {
            timezone_offset_min: still_tz,
            timestamp: SonyTimestamp {
                year: read_u16_le(data, 0x2a),
                month: data[0x2c],
                day: data[0x2d],
                hour: data[0x2e],
                minute: data[0x2f],
                second: data[0x30],
                tz_offset_min: Some(still_tz),
            },
            count: read_u32_le(data, 0x38),
            folder_inp_id: (still_folder != 0).then_some(still_folder),
        };

        let video_tz = read_i16_le(data, 0xa0);
        let video_folder = read_u32_le(data, 0x10c);
        let video_summary = PrvCategorySummary {
            timezone_offset_min: video_tz,
            timestamp: SonyTimestamp {
                year: read_u16_le(data, 0xa2),
                month: data[0xa4],
                day: data[0xa5],
                hour: data[0xa6],
                minute: data[0xa7],
                second: data[0xa8],
                tz_offset_min: Some(video_tz),
            },
            count: read_u32_le(data, 0xb0),
            folder_inp_id: (video_folder != 0).then_some(video_folder),
        };

        let overall_tz = read_i16_le(data, 0x124);
        let overall_timestamp = SonyTimestamp {
            year: read_u16_le(data, 0x126),
            month: data[0x128],
            day: data[0x129],
            hour: data[0x12a],
            minute: data[0x12b],
            second: data[0x12c],
            tz_offset_min: Some(overall_tz),
        };
        let overall_still_count = read_u32_le(data, 0x134);
        let overall_video_count = read_u32_le(data, 0x14c);
        let next_display_index = read_u32_le(data, 0x158);

        let header = PrvHeader {
            total_display_items,
            db_uuid: Uuid16(uuid_bytes),
            last_update_utc,
            still_summary,
            video_summary,
            overall_timestamp,
            overall_still_count,
            overall_video_count,
            next_display_index,
        };

        let n = total_display_items as usize;
        let mut primary_entries = Vec::with_capacity(n);
        for i in 0..n {
            let off = 0x200 + i * 36;
            if off + 36 > data.len() {
                break;
            }
            let media_key = read_u32_le(data, off);
            let kind_flags = read_u32_le(data, off + 4);
            let capture_local_raw = read_u32_le(data, off + 8);
            let inp_record_id = read_u32_le(data, off + 12);
            let display_index = read_u32_le(data, off + 16);
            let flags = read_u16_le(data, off + 20);
            let tz_min = read_i16_le(data, off + 22);
            let kind = match kind_flags & 0xff {
                0x05 => PrvItemKind::Still,
                0x04 => PrvItemKind::Video,
                other => PrvItemKind::Other(other),
            };
            primary_entries.push(PrvPrimaryEntry {
                index: i,
                media_key,
                kind_flags,
                kind,
                capture_local: SonyTimestamp::from_avf_epoch_1972(capture_local_raw, Some(tz_min)),
                capture_local_raw,
                inp_record_id,
                display_index,
                flags,
                timezone_offset_min: tz_min,
            });
        }

        let lookup_base = 0x200 + n * 36;
        let mut lookup_entries = Vec::with_capacity(n);
        for i in 0..n {
            let off = lookup_base + i * 12;
            if off + 12 > data.len() {
                break;
            }
            lookup_entries.push(PrvLookupEntry {
                index: i,
                key: read_u32_le(data, off),
                flags_or_parent: read_u32_le(data, off + 4),
                inp_record_id: read_u32_le(data, off + 8),
            });
        }

        Ok(Self {
            header,
            primary_entries,
            lookup_entries,
            total_file_bytes: data.len() as u64,
        })
    }

    pub fn open(path: &Path) -> Result<Self, SonyError> {
        let data = std::fs::read(path)?;
        Self::parse_bytes(&data)
    }
}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_i16_le(buf: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_truncated_prv() {
        let err = PrvIndex::parse_bytes(&[0u8; 64]).unwrap_err();
        assert!(matches!(err, SonyError::Truncated { .. }));
    }

    #[test]
    fn parses_real_card_prv00001_bin() {
        let path = Path::new(r"D:\AVF_INFO\PRV00001.BIN");
        if !path.exists() {
            return;
        }
        let prv = PrvIndex::open(path).expect("parse PRV00001.BIN");
        assert_eq!(prv.header.total_display_items, 170);
        assert_eq!(
            prv.header.db_uuid.format_hyphenated(),
            "04c65d1e-763e-4364-8021-38d60b35bb52"
        );
        assert_eq!(prv.header.still_summary.count, 169);
        assert_eq!(prv.header.still_summary.folder_inp_id, Some(0x0921));
        assert_eq!(prv.header.still_summary.timezone_offset_min, 420);
        assert_eq!(prv.header.video_summary.count, 1);
        assert_eq!(prv.header.video_summary.folder_inp_id, Some(0x0bb9));
        assert_eq!(prv.header.next_display_index, 171);

        assert_eq!(prv.primary_entries.len(), 170);
        assert_eq!(prv.lookup_entries.len(), 170);

        let stills = prv
            .primary_entries
            .iter()
            .filter(|e| e.kind == PrvItemKind::Still)
            .count();
        let videos = prv
            .primary_entries
            .iter()
            .filter(|e| e.kind == PrvItemKind::Video)
            .count();
        assert_eq!(stills, 169);
        assert_eq!(videos, 1);

        let first = &prv.primary_entries[0];
        assert_eq!(first.inp_record_id, 2341);
        assert_eq!(first.display_index, 1);
        assert_eq!(first.capture_local.format_iso(), "2026-12-19 08:34:05 +07:00");

        let video = prv
            .primary_entries
            .iter()
            .find(|e| e.kind == PrvItemKind::Video)
            .expect("video entry");
        assert_eq!(video.inp_record_id, 3005);
        assert_eq!(video.display_index, 81);
    }
}
