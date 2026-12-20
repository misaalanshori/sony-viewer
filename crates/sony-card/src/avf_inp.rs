use std::collections::BTreeMap;
use std::path::Path;

use crate::types::{SonyError, SonyTimestamp, Uuid16};

#[derive(Debug, Clone)]
pub struct HeaderTlv {
    pub offset: usize,
    pub length: u32,
    pub tag: u16,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootDirEntry {
    pub dir_id: u8,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotPoolDescriptor {
    pub slot_size: u32,
    pub used_slots: u32,
    pub bitmap_record_id: u32,
    pub file_index: u16,
    pub filename: String,
    pub max_entries: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbnailFileDescriptor {
    pub width: u16,
    pub height: u16,
    pub slot_bytes: u32,
    pub bitmap_record_id: u32,
    pub filename: String,
}

#[derive(Debug, Clone)]
pub struct AvfInpHeader {
    pub header_block_size: u32,
    pub header_data_len: u32,
    pub version_major: u16,
    pub version_minor: u16,
    pub created_utc_raw: Option<u32>,
    pub modified_utc_raw: Option<u32>,
    pub uuid: Option<Uuid16>,
    pub timezone_offset_min: Option<i16>,
    pub profile_table_record_id: Option<u32>,
    pub root_dirs: Vec<RootDirEntry>,
    pub slot_pool: Option<SlotPoolDescriptor>,
    pub thumbnail_file: Option<ThumbnailFileDescriptor>,
    pub tlvs: Vec<HeaderTlv>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTlv {
    pub tag: u16,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct RootRecord {
    pub child_ids: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct CategoryRecord {
    pub item_count: Option<u64>,
    pub child_ids: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct TimelineRecord {
    pub child_ids: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct MediaEntryRecord {
    pub file_size: u64,
    pub duration_ms: u32,
    pub profile_index: u16,
    pub flags_or_seq: [u8; 8],
    pub capture_local_raw: u32,
    pub modify_local_raw: u32,
    pub root_dir_id: u8,
    pub relative_path: String,
    pub timezone_offset_min: Option<i16>,
    pub linked_raw_id: Option<u32>,
    pub linked_jpeg_id: Option<u32>,
    pub metadata_record_id: Option<u32>,
    pub video_created_utc_raw: Option<u32>,
    pub umid: Option<[u8; 32]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecProfileEntry {
    pub video_fourcc: String,
    pub width: u16,
    pub height: u16,
    pub video_profile_bytes: [u8; 4],
    pub video_bitrate: u32,
    pub audio_fourcc: String,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
}

#[derive(Debug, Clone)]
pub struct BitmapRecord {
    pub total_bytes: usize,
    pub set_bit_count: usize,
    pub raw_prefix: Vec<u8>,
    pub bytes: Vec<u8>,
}

impl BitmapRecord {
    pub fn is_bit_set(&self, index: usize) -> bool {
        let byte_idx = index / 8;
        let bit_idx = 7 - (index % 8);
        self.bytes
            .get(byte_idx)
            .is_some_and(|b| (b & (1 << bit_idx)) != 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceDetectionEntry {
    pub pts: u32,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub score_or_id: u16,
    pub raw_bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct SceneMetadataRecord {
    pub signature: String,
    pub timescale: u32,
    pub entry_stride: u16,
    pub faces: Vec<FaceDetectionEntry>,
}

#[derive(Debug, Clone)]
pub enum InpRecordBody {
    Root(RootRecord),
    Category(CategoryRecord),
    Timeline(TimelineRecord),
    Media(MediaEntryRecord),
    ProfileTable(Vec<CodecProfileEntry>),
    Bitmap(BitmapRecord),
    SceneMetadata(SceneMetadataRecord),
    Unknown(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct InpRecord {
    pub id: u32,
    pub rec_type: u16,
    pub parent_id: u32,
    pub subtype: u16,
    pub created_raw: Option<u32>,
    pub modified_raw: Option<u32>,
    pub alloc_bytes: u32,
    pub block_count: usize,
    pub raw_length: u32,
    pub body: InpRecordBody,
    pub raw_tlvs: Vec<RecordTlv>,
}

#[derive(Debug, Clone)]
pub struct ShadowDbRegion {
    pub offset: u64,
    pub version_major: u16,
    pub version_minor: u16,
    pub created_utc: Option<SonyTimestamp>,
    pub modified_utc: Option<SonyTimestamp>,
    pub uuid: Option<Uuid16>,
    pub used_slots: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AvfInpDatabase {
    pub header: AvfInpHeader,
    pub records: BTreeMap<u32, InpRecord>,
    pub total_file_bytes: u64,
    pub bnp_matches: Option<bool>,
    pub bnp_size: Option<u64>,
    pub shadow_regions: Vec<ShadowDbRegion>,
}

impl AvfInpDatabase {
    pub fn parse_bytes(data: &[u8]) -> Result<Self, SonyError> {
        let header = parse_header(data, 0)?;
        let pool_start = header.header_block_size as usize;
        let (slot_size, used_slots) = match &header.slot_pool {
            Some(p) => (p.slot_size as usize, p.used_slots as usize),
            None => (128usize, 0usize),
        };
        if slot_size < 18 {
            return Err(SonyError::InvalidFormat(format!(
                "invalid INP slot_size {slot_size}"
            )));
        }

        let mut records = BTreeMap::new();
        for sid in 1..=used_slots {
            let slot_off = pool_start.saturating_add((sid - 1).saturating_mul(slot_size));
            if slot_off + slot_size > data.len() {
                break;
            }
            if data[slot_off] != 1 {
                continue;
            }
            let (alloc_bytes, block_count, payload) =
                read_slot_chain(data, pool_start, slot_size, used_slots, sid)?;
            if payload.len() < 12 {
                continue;
            }
            let raw_length = read_u32_be(&payload, 0);
            let rec_type = read_u16_be(&payload, 4);
            let parent_id = read_u32_be(&payload, 6);
            let subtype = read_u16_be(&payload, 10);
            let end = (raw_length as usize).min(payload.len());
            let body_slice = &payload[..end];

            let (created_raw, modified_raw) =
                if matches!(rec_type, 0x0001 | 0x0002 | 0x0004 | 0x0011 | 0x0032)
                    && body_slice.len() >= 20
                {
                    (
                        Some(read_u32_be(body_slice, 12)),
                        Some(read_u32_be(body_slice, 16)),
                    )
                } else {
                    (None, None)
                };

            let (body, raw_tlvs) = parse_record_body(rec_type, body_slice);
            records.insert(
                sid as u32,
                InpRecord {
                    id: sid as u32,
                    rec_type,
                    parent_id,
                    subtype,
                    created_raw,
                    modified_raw,
                    alloc_bytes,
                    block_count,
                    raw_length,
                    body,
                    raw_tlvs,
                },
            );
        }

        let scan_start = align_up(pool_start.saturating_add(used_slots.saturating_mul(slot_size)), 0x10000);
        let shadow_regions = scan_shadow_regions(data, scan_start);

        Ok(Self {
            header,
            records,
            total_file_bytes: data.len() as u64,
            bnp_matches: None,
            bnp_size: None,
            shadow_regions,
        })
    }

    pub fn open_pair(inp_path: &Path, bnp_path: Option<&Path>) -> Result<Self, SonyError> {
        let inp_bytes = std::fs::read(inp_path)?;
        let mut db = Self::parse_bytes(&inp_bytes)?;
        if let Some(bnp) = bnp_path
            && bnp.exists()
        {
            let bnp_bytes = std::fs::read(bnp)?;
            db.bnp_size = Some(bnp_bytes.len() as u64);
            db.bnp_matches = Some(inp_bytes == bnp_bytes);
        }
        Ok(db)
    }

    pub fn record_counts_by_type(&self) -> BTreeMap<u16, usize> {
        let mut counts = BTreeMap::new();
        for rec in self.records.values() {
            *counts.entry(rec.rec_type).or_insert(0) += 1;
        }
        counts
    }

    pub fn root_dir_name(&self, dir_id: u8) -> Option<&str> {
        self.header
            .root_dirs
            .iter()
            .find(|d| d.dir_id == dir_id)
            .map(|d| d.name.as_str())
    }

    pub fn media_records(&self) -> impl Iterator<Item = (&InpRecord, &MediaEntryRecord)> {
        self.records.values().filter_map(|r| match &r.body {
            InpRecordBody::Media(m) => Some((r, m)),
            _ => None,
        })
    }

    pub fn profiles(&self) -> &[CodecProfileEntry] {
        self.records
            .values()
            .find_map(|r| match &r.body {
                InpRecordBody::ProfileTable(p) => Some(p.as_slice()),
                _ => None,
            })
            .unwrap_or(&[])
    }
}

#[inline]
fn read_u16_be(buf: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_i16_be(buf: &[u8], off: usize) -> i16 {
    i16::from_be_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32_be(buf: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u64_be(buf: &[u8], off: usize) -> u64 {
    u64::from_be_bytes([
        buf[off], buf[off + 1], buf[off + 2], buf[off + 3],
        buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7],
    ])
}

fn align_up(val: usize, align: usize) -> usize {
    if align == 0 {
        val
    } else {
        val.div_ceil(align) * align
    }
}

fn parse_header(data: &[u8], base: usize) -> Result<AvfInpHeader, SonyError> {
    if data.len() < base + 12 {
        return Err(SonyError::Truncated {
            offset: base,
            expected: 12,
            actual: data.len().saturating_sub(base),
        });
    }
    let header_block_size = read_u32_be(data, base);
    let header_data_len = read_u32_be(data, base + 4);
    let version_major = read_u16_be(data, base + 8);
    let version_minor = read_u16_be(data, base + 10);
    if header_block_size == 0 || header_data_len < 12 {
        return Err(SonyError::InvalidFormat(format!(
            "invalid INP header size={header_block_size:#x}, data_len={header_data_len:#x}"
        )));
    }
    let end = base.saturating_add(header_data_len as usize).min(data.len());
    let mut tlvs = Vec::new();
    let mut created_utc_raw = None;
    let mut modified_utc_raw = None;
    let mut uuid = None;
    let mut timezone_offset_min = None;
    let mut profile_table_record_id = None;
    let mut root_dirs = Vec::new();
    let mut slot_pool = None;
    let mut thumbnail_file = None;

    let mut pos = base + 12;
    while pos + 6 <= end {
        let len = read_u32_be(data, pos);
        let tag = read_u16_be(data, pos + 4);
        if len < 6 || pos + len as usize > end {
            break;
        }
        let payload = data[pos + 6..pos + len as usize].to_vec();
        match tag {
            0x0001 if payload.len() >= 12 => {
                created_utc_raw = Some(read_u32_be(&payload, 4));
                modified_utc_raw = Some(read_u32_be(&payload, 8));
            }
            0x0002 if payload.len() == 16 => {
                let mut u = [0u8; 16];
                u.copy_from_slice(&payload);
                uuid = Some(Uuid16(u));
            }
            0x0004 if payload.len() >= 2 => {
                let count = read_u16_be(&payload, 0) as usize;
                let mut p = 2;
                for _ in 0..count {
                    if p + 2 > payload.len() {
                        break;
                    }
                    let elen = payload[p] as usize;
                    let dir_id = payload[p + 1];
                    if elen < 2 || p + elen > payload.len() {
                        break;
                    }
                    let raw = &payload[p + 2..p + elen];
                    let nul = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                    let name = String::from_utf8_lossy(&raw[..nul]).into_owned();
                    root_dirs.push(RootDirEntry { dir_id, name });
                    p += elen;
                }
            }
            0x0005 if payload.len() >= 4 => {
                profile_table_record_id = Some(read_u32_be(&payload, 0));
            }
            0x0006 if payload.len() >= 15 => {
                let slot_size = read_u32_be(&payload, 0);
                let used_slots = read_u32_be(&payload, 4);
                let bitmap_record_id = read_u32_be(&payload, 8);
                let file_index = read_u16_be(&payload, 12);
                let name_slice = &payload[14..];
                let nul = name_slice
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(name_slice.len());
                let filename = String::from_utf8_lossy(&name_slice[..nul]).into_owned();
                let max_off = 14 + nul + 1;
                let max_entries = if max_off + 4 <= payload.len() {
                    read_u32_be(&payload, max_off)
                } else {
                    0
                };
                slot_pool = Some(SlotPoolDescriptor {
                    slot_size,
                    used_slots,
                    bitmap_record_id,
                    file_index,
                    filename,
                    max_entries,
                });
            }
            0x0011 if payload.len() >= 2 => {
                timezone_offset_min = Some(read_i16_be(&payload, 0));
            }
            0x0021 if payload.len() >= 23 => {
                let width = read_u16_be(&payload, 4);
                let height = read_u16_be(&payload, 6);
                let slot_bytes = read_u32_be(&payload, 8);
                let bitmap_record_id = read_u32_be(&payload, 16);
                let name_slice = &payload[22..];
                let nul = name_slice
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(name_slice.len());
                let filename = String::from_utf8_lossy(&name_slice[..nul]).into_owned();
                thumbnail_file = Some(ThumbnailFileDescriptor {
                    width,
                    height,
                    slot_bytes,
                    bitmap_record_id,
                    filename,
                });
            }
            _ => {}
        }
        tlvs.push(HeaderTlv {
            offset: pos,
            length: len,
            tag,
            payload,
        });
        pos += len as usize;
    }

    Ok(AvfInpHeader {
        header_block_size,
        header_data_len,
        version_major,
        version_minor,
        created_utc_raw,
        modified_utc_raw,
        uuid,
        timezone_offset_min,
        profile_table_record_id,
        root_dirs,
        slot_pool,
        thumbnail_file,
        tlvs,
    })
}

fn read_slot_chain(
    data: &[u8],
    pool_start: usize,
    slot_size: usize,
    used_slots: usize,
    start_id: usize,
) -> Result<(u32, usize, Vec<u8>), SonyError> {
    let start_off = pool_start + (start_id - 1) * slot_size;
    let first = &data[start_off..start_off + slot_size];
    let mut cur = read_u32_be(first, 10) as usize;
    let alloc_bytes = read_u32_be(first, 14);
    let mut payload = Vec::with_capacity(alloc_bytes as usize + 18);
    payload.extend_from_slice(&first[18..]);
    let mut block_count = 1usize;
    let max_hops = used_slots.max(1);
    while cur != 0 {
        if cur > used_slots || block_count > max_hops {
            return Err(SonyError::InvalidFormat(format!(
                "broken or cyclic slot chain at slot {start_id} -> {cur}"
            )));
        }
        let off = pool_start.saturating_add((cur - 1).saturating_mul(slot_size));
        if off + slot_size > data.len() {
            break;
        }
        let cs = &data[off..off + slot_size];
        if cs[0] != 2 {
            break;
        }
        payload.extend_from_slice(&cs[14..]);
        cur = read_u32_be(cs, 10) as usize;
        block_count += 1;
    }
    Ok((alloc_bytes, block_count, payload))
}

fn parse_tlvs(buf: &[u8], mut pos: usize) -> Vec<RecordTlv> {
    let mut out = Vec::new();
    while pos + 6 <= buf.len() {
        // Skip zero alignment padding bytes between path strings and TLVs.
        if read_u32_be(buf, pos) == 0 {
            if buf[pos..].iter().all(|&b| b == 0) {
                break;
            }
            pos += 1;
            continue;
        }
        let len = read_u32_be(buf, pos);
        let tag = read_u16_be(buf, pos + 4);
        if len < 6 || pos + len as usize > buf.len() {
            break;
        }
        out.push(RecordTlv {
            tag,
            value: buf[pos + 6..pos + len as usize].to_vec(),
        });
        pos += len as usize;
    }
    out
}

fn parse_child_id_tlv(value: &[u8]) -> Vec<u32> {
    // Format: [kind: u8, pad: u8, u32 BE ids...]
    if value.len() < 2 {
        return Vec::new();
    }
    let mut ids = Vec::new();
    let mut p = 2;
    while p + 4 <= value.len() {
        ids.push(read_u32_be(value, p));
        p += 4;
    }
    ids
}

fn parse_record_body(rec_type: u16, buf: &[u8]) -> (InpRecordBody, Vec<RecordTlv>) {
    match rec_type {
        0x0001 => {
            let tlvs = parse_tlvs(buf, 20);
            let mut child_ids = Vec::new();
            for t in &tlvs {
                if t.tag == 0x0101 {
                    child_ids.extend(parse_child_id_tlv(&t.value));
                }
            }
            (InpRecordBody::Root(RootRecord { child_ids }), tlvs)
        }
        0x0002 => {
            let tlvs = parse_tlvs(buf, 20);
            let mut item_count = None;
            let mut child_ids = Vec::new();
            for t in &tlvs {
                match t.tag {
                    0x0127 if t.value.len() >= 6 => {
                        let cnt = ((u64::from(read_u16_be(&t.value, 0))) << 32)
                            | u64::from(read_u32_be(&t.value, 2));
                        item_count = Some(cnt);
                    }
                    0x0101 => child_ids.extend(parse_child_id_tlv(&t.value)),
                    _ => {}
                }
            }
            (
                InpRecordBody::Category(CategoryRecord {
                    item_count,
                    child_ids,
                }),
                tlvs,
            )
        }
        0x0004 => {
            let tlvs = parse_tlvs(buf, 20);
            let mut child_ids = Vec::new();
            for t in &tlvs {
                if t.tag == 0x0101 {
                    child_ids.extend(parse_child_id_tlv(&t.value));
                }
            }
            (InpRecordBody::Timeline(TimelineRecord { child_ids }), tlvs)
        }
        0x0011 => {
            if buf.len() < 0x48 {
                return (InpRecordBody::Unknown(buf.to_vec()), Vec::new());
            }
            let file_size = read_u64_be(buf, 0x14);
            let duration_ms = read_u32_be(buf, 0x1c);
            let profile_index = read_u16_be(buf, 0x20);
            let mut flags_or_seq = [0u8; 8];
            flags_or_seq.copy_from_slice(&buf[0x22..0x2a]);
            let capture_local_raw = read_u32_be(buf, 0x2a);
            let modify_local_raw = read_u32_be(buf, 0x2e);
            let root_dir_id = buf[0x32];
            // Fixed 21-byte path field at 0x33..0x48 (zero-padded if shorter; no null if len==21).
            let path_field = &buf[0x33..0x48];
            let path_end = path_field
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(path_field.len());
            let relative_path = String::from_utf8_lossy(&path_field[..path_end]).into_owned();
            // Trailing TLVs always begin at 0x48 (skipping any 0x00 padding inside parse_tlvs).
            let tlvs = parse_tlvs(buf, 0x48);

            let mut timezone_offset_min = None;
            let mut linked_raw_id = None;
            let mut linked_jpeg_id = None;
            let mut metadata_record_id = None;
            let mut video_created_utc_raw = None;
            let mut umid = None;

            for t in &tlvs {
                match t.tag {
                    0x0122 if t.value.len() >= 2 => {
                        timezone_offset_min = Some(read_i16_be(&t.value, 0));
                    }
                    0x0104 if t.value.len() >= 4 => {
                        linked_raw_id = Some(read_u32_be(&t.value, 0));
                    }
                    0x0105 if t.value.len() >= 4 => {
                        linked_jpeg_id = Some(read_u32_be(&t.value, 0));
                    }
                    0x0101 if t.value.len() >= 6 => {
                        metadata_record_id = Some(read_u32_be(&t.value, 2));
                    }
                    0x0129 if t.value.len() >= 6 => {
                        video_created_utc_raw = Some(read_u32_be(&t.value, 2));
                        if t.value.len() >= 42 {
                            let mut u = [0u8; 32];
                            u.copy_from_slice(&t.value[10..42]);
                            umid = Some(u);
                        }
                    }
                    _ => {}
                }
            }
            (
                InpRecordBody::Media(MediaEntryRecord {
                    file_size,
                    duration_ms,
                    profile_index,
                    flags_or_seq,
                    capture_local_raw,
                    modify_local_raw,
                    root_dir_id,
                    relative_path,
                    timezone_offset_min,
                    linked_raw_id,
                    linked_jpeg_id,
                    metadata_record_id,
                    video_created_utc_raw,
                    umid,
                }),
                tlvs,
            )
        }
        0x0021 => {
            let tlvs = parse_tlvs(buf, 12);
            let mut profiles = Vec::new();
            for t in &tlvs {
                if t.tag == 0x0131 && t.value.len() >= 2 {
                    let count = read_u16_be(&t.value, 0) as usize;
                    let mut p = 2;
                    for _ in 0..count {
                        if p + 52 > t.value.len() {
                            break;
                        }
                        let vlen = read_u32_be(&t.value, p) as usize;
                        if vlen < 52 || p + vlen > t.value.len() {
                            break;
                        }
                        let vbuf = &t.value[p..p + vlen];
                        let video_fourcc = String::from_utf8_lossy(&vbuf[16..20]).into_owned();
                        let mut video_profile_bytes = [0u8; 4];
                        video_profile_bytes.copy_from_slice(&vbuf[20..24]);
                        let video_bitrate = read_u32_be(vbuf, 28);
                        let width = read_u16_be(vbuf, 44);
                        let height = read_u16_be(vbuf, 46);
                        p += vlen;

                        let mut audio_fourcc = String::new();
                        let mut audio_sample_rate = 0u32;
                        let mut audio_channels = 0u32;
                        if p + 44 <= t.value.len() {
                            let alen = read_u32_be(&t.value, p) as usize;
                            if alen >= 44 && p + alen <= t.value.len() {
                                let abuf = &t.value[p..p + alen];
                                audio_fourcc = String::from_utf8_lossy(&abuf[16..20])
                                    .trim_end_matches('\0')
                                    .to_string();
                                audio_sample_rate = read_u32_be(abuf, 36);
                                audio_channels = read_u32_be(abuf, 40);
                                p += alen;
                            }
                        }
                        profiles.push(CodecProfileEntry {
                            video_fourcc,
                            width,
                            height,
                            video_profile_bytes,
                            video_bitrate,
                            audio_fourcc,
                            audio_sample_rate,
                            audio_channels,
                        });
                    }
                }
            }
            (InpRecordBody::ProfileTable(profiles), tlvs)
        }
        0x0024 => {
            let tlvs = parse_tlvs(buf, 12);
            let bytes = tlvs
                .iter()
                .find(|t| t.tag == 0x0134)
                .map(|t| t.value.clone())
                .unwrap_or_default();
            let set_bit_count: usize = bytes.iter().map(|b| b.count_ones() as usize).sum();
            let raw_prefix = bytes.iter().copied().take(32).collect();
            (
                InpRecordBody::Bitmap(BitmapRecord {
                    total_bytes: bytes.len(),
                    set_bit_count,
                    raw_prefix,
                    bytes,
                }),
                tlvs,
            )
        }
        0x0032 => {
            let tlvs = parse_tlvs(buf, 20);
            let mut signature = String::new();
            let mut timescale = 0u32;
            let mut entry_stride = 0u16;
            let mut faces = Vec::new();
            if let Some(t) = tlvs.iter().find(|t| t.tag == 0x0126)
                && t.value.len() >= 0x32 + 42
            {
                let v = &t.value;
                // Sony analysis header starts at offset 0x2a inside 0x0126 payload.
                timescale = read_u32_be(v, 0x2a);
                let count = read_u16_be(v, 0x2e) as usize;
                entry_stride = read_u16_be(v, 0x30);
                let base = 0x32;
                if entry_stride >= 16 && base + entry_stride as usize <= v.len() {
                    let hdr_entry = &v[base..base + entry_stride as usize];
                    let nul = hdr_entry
                        .iter()
                        .position(|&b| b == 0)
                        .unwrap_or(hdr_entry.len().min(20));
                    signature = String::from_utf8_lossy(&hdr_entry[..nul]).into_owned();
                    for i in 1..=count {
                        let off = base + i * entry_stride as usize;
                        if off + entry_stride as usize > v.len() {
                            break;
                        }
                        let e = &v[off..off + entry_stride as usize];
                        faces.push(FaceDetectionEntry {
                            pts: read_u32_be(e, 1),
                            x: read_u16_be(e, 5),
                            y: read_u16_be(e, 7),
                            width: read_u16_be(e, 9),
                            height: read_u16_be(e, 11),
                            score_or_id: read_u16_be(e, 15),
                            raw_bytes: e.to_vec(),
                        });
                    }
                }
            }
            (
                InpRecordBody::SceneMetadata(SceneMetadataRecord {
                    signature,
                    timescale,
                    entry_stride,
                    faces,
                }),
                tlvs,
            )
        }
        _ => (InpRecordBody::Unknown(buf.to_vec()), Vec::new()),
    }
}

fn scan_shadow_regions(data: &[u8], start: usize) -> Vec<ShadowDbRegion> {
    let mut regions = Vec::new();
    let mut off = start;
    while off + 12 <= data.len() {
        if read_u32_be(data, off) == 0x4000 {
            let ver_maj = read_u16_be(data, off + 8);
            let ver_min = read_u16_be(data, off + 10);
            if ver_maj == 2
                && let Ok(hdr) = parse_header(data, off)
            {
                let tz = hdr.timezone_offset_min.unwrap_or(0);
                regions.push(ShadowDbRegion {
                    offset: off as u64,
                    version_major: ver_maj,
                    version_minor: ver_min,
                    created_utc: hdr
                        .created_utc_raw
                        .map(|s| SonyTimestamp::from_avf_epoch_1972_utc_as_local(s, tz)),
                    modified_utc: hdr
                        .modified_utc_raw
                        .map(|s| SonyTimestamp::from_avf_epoch_1972_utc_as_local(s, tz)),
                    uuid: hdr.uuid,
                    used_slots: hdr.slot_pool.map(|p| p.used_slots),
                });
            }
        }
        off += 0x10000;
    }
    regions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_tlv(buf: &mut Vec<u8>, tag: u16, payload: &[u8]) {
        let len = (6 + payload.len()) as u32;
        buf.extend_from_slice(&len.to_be_bytes());
        buf.extend_from_slice(&tag.to_be_bytes());
        buf.extend_from_slice(payload);
    }

    fn make_synthetic_inp() -> Vec<u8> {
        let mut header_tlvs = Vec::new();
        // 0x0001 timestamps
        let mut t1 = vec![0u8; 36];
        t1[4..8].copy_from_slice(&0x6763_7807u32.to_be_bytes());
        t1[8..12].copy_from_slice(&0x6764_07b4u32.to_be_bytes());
        push_tlv(&mut header_tlvs, 0x0001, &t1);
        // 0x0002 UUID
        push_tlv(
            &mut header_tlvs,
            0x0002,
            &[
                0x04, 0xc6, 0x5d, 0x1e, 0x76, 0x3e, 0x43, 0x64,
                0x80, 0x21, 0x38, 0xd6, 0x0b, 0x35, 0xbb, 0x52,
            ],
        );
        // 0x0004 Root dirs
        let mut dirs = Vec::new();
        dirs.extend_from_slice(&2u16.to_be_bytes());
        dirs.extend_from_slice(&[0x07, 0x02]);
        dirs.extend_from_slice(b"DCIM\0");
        dirs.extend_from_slice(&[0x09, 0x03]);
        dirs.extend_from_slice(b"M4ROOT\0");
        push_tlv(&mut header_tlvs, 0x0004, &dirs);
        // 0x0006 Slot pool (2 slots)
        let mut pool = Vec::new();
        pool.extend_from_slice(&128u32.to_be_bytes());
        pool.extend_from_slice(&2u32.to_be_bytes());
        pool.extend_from_slice(&0u32.to_be_bytes());
        pool.extend_from_slice(&1u16.to_be_bytes());
        pool.extend_from_slice(b"AVIN0001.INP\0");
        pool.extend_from_slice(&10000u32.to_be_bytes());
        push_tlv(&mut header_tlvs, 0x0006, &pool);
        // 0x0011 Timezone
        push_tlv(&mut header_tlvs, 0x0011, &420i16.to_be_bytes());

        let mut data = vec![0u8; 0x4000 + 2 * 128];
        let total_len = (12 + header_tlvs.len()) as u32;
        data[0..4].copy_from_slice(&0x4000u32.to_be_bytes());
        data[4..8].copy_from_slice(&total_len.to_be_bytes());
        data[8..10].copy_from_slice(&2u16.to_be_bytes());
        data[10..12].copy_from_slice(&0x010bu16.to_be_bytes());
        data[12..12 + header_tlvs.len()].copy_from_slice(&header_tlvs);

        // Multi-slot 0x0011 media record spanning slot 1 -> slot 2
        let mut rec = Vec::new();
        rec.extend_from_slice(&0u32.to_be_bytes()); // placeholder len
        rec.extend_from_slice(&0x0011u16.to_be_bytes());
        rec.extend_from_slice(&99u32.to_be_bytes()); // parent
        rec.extend_from_slice(&0x0002u16.to_be_bytes()); // subtype
        rec.extend_from_slice(&0x6763_da7cu32.to_be_bytes()); // created
        rec.extend_from_slice(&0x6763_da7cu32.to_be_bytes()); // modified
        rec.extend_from_slice(&24_996_608u64.to_be_bytes()); // file size
        rec.extend_from_slice(&0u32.to_be_bytes()); // duration ms
        rec.extend_from_slice(&2u16.to_be_bytes()); // profile idx
        rec.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 2]); // flags_or_seq
        rec.extend_from_slice(&0x6763_da7cu32.to_be_bytes()); // capture_local
        rec.extend_from_slice(&0x6763_da7cu32.to_be_bytes()); // modify_local
        rec.push(2); // root_dir_id = DCIM
        rec.extend_from_slice(b"100MSDCF/ISA07532.ARW"); // exact 21-byte path field (0x33..0x48)
        push_tlv(&mut rec, 0x0122, &420i16.to_be_bytes());
        push_tlv(&mut rec, 0x0105, &2341u32.to_be_bytes());
        // Pad to >110B so it spills into slot 2
        let pad_len = 130usize.saturating_sub(rec.len());
        rec.extend(std::iter::repeat_n(0u8, pad_len));
        let rec_len = rec.len() as u32;
        rec[0..4].copy_from_slice(&rec_len.to_be_bytes());

        // Slot 1 (start, next=2)
        let s1 = 0x4000;
        data[s1] = 1;
        data[s1 + 10..s1 + 14].copy_from_slice(&2u32.to_be_bytes());
        data[s1 + 14..s1 + 18].copy_from_slice(&228u32.to_be_bytes());
        data[s1 + 18..s1 + 128].copy_from_slice(&rec[..110]);
        // Slot 2 (cont, next=0)
        let s2 = 0x4000 + 128;
        data[s2] = 2;
        data[s2 + 10..s2 + 14].copy_from_slice(&0u32.to_be_bytes());
        let rem = rec.len() - 110;
        data[s2 + 14..s2 + 14 + rem].copy_from_slice(&rec[110..]);
        data
    }

    #[test]
    fn parses_synthetic_header_and_multi_slot_media_record() {
        let buf = make_synthetic_inp();
        let db = AvfInpDatabase::parse_bytes(&buf).expect("parse synthetic INP");
        assert_eq!(db.header.header_block_size, 0x4000);
        assert_eq!(db.header.timezone_offset_min, Some(420));
        assert_eq!(db.root_dir_name(2), Some("DCIM"));
        assert_eq!(db.root_dir_name(3), Some("M4ROOT"));
        assert_eq!(
            db.header.uuid.unwrap().format_hyphenated(),
            "04c65d1e-763e-4364-8021-38d60b35bb52"
        );
        let rec = db.records.get(&1).expect("record 1");
        assert_eq!(rec.rec_type, 0x0011);
        assert_eq!(rec.block_count, 2);
        match &rec.body {
            InpRecordBody::Media(m) => {
                assert_eq!(m.relative_path, "100MSDCF/ISA07532.ARW");
                assert_eq!(m.file_size, 24_996_608);
                assert_eq!(m.profile_index, 2);
                assert_eq!(m.linked_jpeg_id, Some(2341));
                assert_eq!(m.timezone_offset_min, Some(420));
            }
            other => panic!("expected Media, got {other:?}"),
        }
    }

    #[test]
    fn rejects_truncated_inp_header() {
        let err = AvfInpDatabase::parse_bytes(&[0u8; 8]).unwrap_err();
        assert!(matches!(err, SonyError::Truncated { .. }));
    }

    #[test]
    fn parses_real_card_avin0001_inp_and_bnp() {
        let inp = Path::new(r"D:\AVF_INFO\AVIN0001.INP");
        let bnp = Path::new(r"D:\AVF_INFO\AVIN0001.BNP");
        if !inp.exists() {
            return;
        }
        let db = AvfInpDatabase::open_pair(inp, Some(bnp)).expect("parse real INP/BNP");
        assert_eq!(db.bnp_matches, Some(true));
        assert_eq!(
            db.header.uuid.unwrap().format_hyphenated(),
            "04c65d1e-763e-4364-8021-38d60b35bb52"
        );
        assert_eq!(db.header.timezone_offset_min, Some(420));
        assert_eq!(db.header.root_dirs.len(), 4);
        assert_eq!(db.root_dir_name(1), Some("MP_ROOT"));
        assert_eq!(db.root_dir_name(2), Some("DCIM"));
        assert_eq!(db.root_dir_name(3), Some("M4ROOT"));
        assert_eq!(db.root_dir_name(4), Some("AUDIO"));

        let pool = db.header.slot_pool.as_ref().expect("slot pool");
        assert_eq!(pool.slot_size, 128);
        assert_eq!(pool.used_slots, 3368);
        assert_eq!(pool.bitmap_record_id, 134);
        assert_eq!(pool.filename, "AVIN0001.INP");

        let thumb = db.header.thumbnail_file.as_ref().expect("thumb file");
        assert_eq!((thumb.width, thumb.height, thumb.slot_bytes), (160, 120, 12288));
        assert_eq!(thumb.filename, "AVIN0001.INT");
        assert_eq!(thumb.bitmap_record_id, 2310);

        let counts = db.record_counts_by_type();
        assert_eq!(db.records.len(), 425);
        assert_eq!(counts.get(&0x0001), Some(&1));
        assert_eq!(counts.get(&0x0002), Some(&12));
        assert_eq!(counts.get(&0x0004), Some(&5));
        assert_eq!(counts.get(&0x0011), Some(&339));
        assert_eq!(counts.get(&0x0021), Some(&1));
        assert_eq!(counts.get(&0x0024), Some(&2));
        assert_eq!(counts.get(&0x0032), Some(&65));

        let profiles = db.profiles();
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[0].video_fourcc, "JPEG");
        assert_eq!((profiles[0].width, profiles[0].height), (6000, 4000));
        assert_eq!(profiles[1].video_fourcc, "SRAW");
        assert_eq!(profiles[2].video_fourcc, "avc1");
        assert_eq!((profiles[2].width, profiles[2].height), (1920, 1080));
        assert_eq!(profiles[2].audio_fourcc, "LPCM");
        assert_eq!(profiles[2].audio_sample_rate, 48000);
        assert_eq!(profiles[2].audio_channels, 2);

        // Check video face metadata record ID=3007
        let vid_meta = db.records.get(&3007).expect("record 3007");
        match &vid_meta.body {
            InpRecordBody::SceneMetadata(sm) => {
                assert_eq!(sm.timescale, 90000);
                assert_eq!(sm.faces.len(), 76);
                assert_eq!(sm.signature, "DC7303320222000");
            }
            other => panic!("expected SceneMetadata, got {other:?}"),
        }

        // Check shadow DB detected at 0x1a0000
        assert!(
            db.shadow_regions.iter().any(|r| r.offset == 0x1a0000),
            "expected shadow DB at 0x1a0000, found {:?}",
            db.shadow_regions
        );
    }
}
