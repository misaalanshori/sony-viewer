use std::path::Path;

use crate::avf_inp::BitmapRecord;
use crate::types::SonyError;

#[derive(Debug, Clone)]
pub struct IntThumbnailSlot {
    pub slot_index: usize,
    pub offset: u64,
    pub allocated: bool,
    pub jpeg_bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct IntSlackRegion {
    pub offset: u64,
    pub length: u64,
    pub signature: String,
}

#[derive(Debug, Clone)]
pub struct IntThumbnails {
    pub total_file_bytes: u64,
    pub thumb_width: u16,
    pub thumb_height: u16,
    pub slot_bytes: u32,
    pub total_slots: usize,
    pub allocated_count: usize,
    pub thumbnails: Vec<IntThumbnailSlot>,
    pub slack_regions: Vec<IntSlackRegion>,
}

impl IntThumbnails {
    pub fn parse_bytes(
        data: &[u8],
        width: u16,
        height: u16,
        slot_bytes: u32,
        bitmap: Option<&BitmapRecord>,
    ) -> Result<Self, SonyError> {
        let sb = (slot_bytes as usize).max(1);
        let total_slots = data.len() / sb;
        let mut thumbnails = Vec::new();
        let mut allocated_count = 0usize;

        for idx in 0..total_slots {
            let off = idx * sb;
            let slot = &data[off..off + sb];
            let allocated = bitmap.is_some_and(|b| b.is_bit_set(idx));
            if allocated {
                allocated_count += 1;
                if let Some(jpeg) = extract_jpeg(slot) {
                    thumbnails.push(IntThumbnailSlot {
                        slot_index: idx,
                        offset: off as u64,
                        allocated: true,
                        jpeg_bytes: jpeg,
                    });
                }
            }
        }

        // Scan 512-byte blocks for contiguous non-zero slack/remnant regions.
        let mut slack_regions = Vec::new();
        let step = 512usize;
        let mut in_nz = false;
        let mut run_start = 0usize;
        let mut off = 0usize;
        while off < data.len() {
            let end = (off + step).min(data.len());
            let has_nz = data[off..end].iter().any(|&b| b != 0);
            if has_nz && !in_nz {
                run_start = off;
                in_nz = true;
            } else if !has_nz && in_nz {
                slack_regions.push(classify_slack(data, run_start, off - run_start));
                in_nz = false;
            }
            off = end;
        }
        if in_nz {
            slack_regions.push(classify_slack(data, run_start, data.len() - run_start));
        }

        Ok(Self {
            total_file_bytes: data.len() as u64,
            thumb_width: width,
            thumb_height: height,
            slot_bytes,
            total_slots,
            allocated_count,
            thumbnails,
            slack_regions,
        })
    }

    pub fn open(
        path: &Path,
        width: u16,
        height: u16,
        slot_bytes: u32,
        bitmap: Option<&BitmapRecord>,
    ) -> Result<Self, SonyError> {
        let data = std::fs::read(path)?;
        Self::parse_bytes(&data, width, height, slot_bytes, bitmap)
    }
}

fn extract_jpeg(slot: &[u8]) -> Option<Vec<u8>> {
    let start = slot.windows(2).position(|w| w == [0xff, 0xd8])?;
    let mut end = slot.len();
    for i in (start + 2..slot.len().saturating_sub(1)).rev() {
        if slot[i] == 0xff && slot[i + 1] == 0xd9 {
            end = i + 2;
            break;
        }
    }
    Some(slot[start..end].to_vec())
}

fn classify_slack(data: &[u8], start: usize, len: usize) -> IntSlackRegion {
    let sample = &data[start..(start + len).min(start + 256)];
    let signature = if sample.starts_with(b"MOBJ0100") {
        "MOBJ0100 (prior AVCHD MovieObject remnant)".into()
    } else if sample.starts_with(b"INDX0100") {
        "INDX0100 (prior AVCHD Index remnant)".into()
    } else if sample.windows(12).any(|w| w == b"MediaProfile") {
        "MediaProfile XML remnant".into()
    } else if sample.windows(15).any(|w| w == b"NonRealTimeMeta") {
        "NonRealTimeMeta XML remnant".into()
    } else if sample.starts_with(b"\x05\x02") {
        "exFAT directory entry remnant".into()
    } else {
        let preview: String = sample
            .iter()
            .take(32)
            .map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' })
            .collect();
        format!("non-zero data ({preview})")
    };
    IntSlackRegion {
        offset: start as u64,
        length: len as u64,
        signature,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_allocated_jpeg_slots_from_synthetic_int() {
        let slot_bytes = 1024u32;
        let mut data = vec![0u8; (slot_bytes * 4) as usize];
        // Put a minimal JPEG SOI..EOI marker sequence in slot #1
        let fake_jpeg = [0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0xff, 0xd9];
        let s1 = slot_bytes as usize;
        data[s1..s1 + fake_jpeg.len()].copy_from_slice(&fake_jpeg);
        // Set bit index 1 (MSB-first: byte 0 = 0b0100_0000 = 0x40)
        let bmp = BitmapRecord {
            total_bytes: 1,
            set_bit_count: 1,
            raw_prefix: vec![0x40],
            bytes: vec![0x40],
        };

        let int_db = IntThumbnails::parse_bytes(&data, 160, 120, slot_bytes, Some(&bmp))
            .expect("parse synthetic INT");
        assert_eq!(int_db.total_slots, 4);
        assert_eq!(int_db.allocated_count, 1);
        assert_eq!(int_db.thumbnails.len(), 1);
        assert_eq!(int_db.thumbnails[0].slot_index, 1);
        assert_eq!(int_db.thumbnails[0].jpeg_bytes, fake_jpeg);
    }

    #[test]
    fn parses_real_card_avin0001_int() {
        let path = Path::new(r"D:\AVF_INFO\AVIN0001.INT");
        if !path.exists() {
            return;
        }
        let int_db = IntThumbnails::open(path, 160, 120, 12288, None).expect("parse real INT");
        assert_eq!(int_db.total_file_bytes, 2_457_600);
        assert_eq!(int_db.total_slots, 200);
        assert_eq!(int_db.allocated_count, 0);
        assert!(int_db.thumbnails.is_empty());
        assert!(
            !int_db.slack_regions.is_empty(),
            "expected slack remnants to be catalogued"
        );
        assert!(
            int_db
                .slack_regions
                .iter()
                .any(|r| r.signature.contains("MOBJ0100"))
        );
    }
}
