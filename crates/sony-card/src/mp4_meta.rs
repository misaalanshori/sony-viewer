use std::path::Path;

use crate::m4root::NonRealTimeMeta;
use crate::types::SonyError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mp4BoxInfo {
    pub box_type: String,
    pub offset: u64,
    pub size: u64,
    pub depth: usize,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SonyProfBox {
    pub video_fourcc: Option<String>,
    pub video_width: Option<u16>,
    pub video_height: Option<u16>,
    pub video_bitrate: Option<u32>,
    pub audio_fourcc: Option<String>,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KlvTagValue {
    pub tag: u16,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KlvPacket {
    pub key_hex: String,
    pub length: usize,
    pub items: Vec<KlvTagValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtmdSample {
    pub frame_index: usize,
    pub file_offset: u64,
    pub size: u32,
    pub packets: Vec<KlvPacket>,
}

#[derive(Debug, Clone)]
pub struct RtmdTrackInfo {
    pub sample_size: u32,
    pub sample_count: u32,
    pub chunk_offsets: Vec<u64>,
    pub samples_per_chunk: Vec<(u32, u32, u32)>,
    pub sampled_frames: Vec<RtmdSample>,
}

#[derive(Debug, Clone)]
pub struct Mp4Metadata {
    pub file_size: u64,
    pub major_brand: String,
    pub compatible_brands: Vec<String>,
    pub boxes: Vec<Mp4BoxInfo>,
    pub sony_prof: Option<SonyProfBox>,
    pub embedded_nrtm: Option<NonRealTimeMeta>,
    pub rtmd_track: Option<RtmdTrackInfo>,
}

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const PROF_UUID: [u8; 16] = [
    0x50, 0x52, 0x4f, 0x46, 0x21, 0xd2, 0x4f, 0xce,
    0xbb, 0x88, 0x69, 0x5c, 0xfa, 0xc9, 0xc7, 0x40,
];
const USMT_UUID: [u8; 16] = [
    0x55, 0x53, 0x4d, 0x54, 0x21, 0xd2, 0x4f, 0xce,
    0xbb, 0x88, 0x69, 0x5c, 0xfa, 0xc9, 0xc7, 0x40,
];

impl Mp4Metadata {
    pub fn open(path: &Path) -> Result<Self, SonyError> {
        let mut f = File::open(path)?;
        let file_size = f.seek(SeekFrom::End(0))?;
        f.seek(SeekFrom::Start(0))?;

        let mut ctx = WalkCtx::default();
        walk_boxes(&mut f, 0, file_size, 0, &mut ctx)?;

        let rtmd_track = if let Some(mut track) = ctx.rtmd_track {
            let sample_indices: Vec<usize> = match track.sample_count {
                0 => Vec::new(),
                1 => vec![0],
                n => {
                    let mut idxs = vec![0, (n as usize) / 2, (n as usize) - 1];
                    idxs.dedup();
                    idxs
                }
            };
            for idx in sample_indices {
                if let Ok(s) = read_rtmd_from_file(&mut f, &track, idx) {
                    track.sampled_frames.push(s);
                }
            }
            Some(track)
        } else {
            None
        };

        Ok(Self {
            file_size,
            major_brand: ctx.major_brand,
            compatible_brands: ctx.compatible_brands,
            boxes: ctx.boxes,
            sony_prof: ctx.sony_prof,
            embedded_nrtm: ctx.embedded_nrtm,
            rtmd_track,
        })
    }

    pub fn parse_ftyp(bytes: &[u8]) -> (String, Vec<String>) {
        if bytes.len() < 4 {
            return (String::new(), Vec::new());
        }
        let major = String::from_utf8_lossy(&bytes[0..4]).into_owned();
        let mut compat = Vec::new();
        let mut p = 8;
        while p + 4 <= bytes.len() {
            compat.push(String::from_utf8_lossy(&bytes[p..p + 4]).into_owned());
            p += 4;
        }
        (major, compat)
    }

    pub fn read_rtmd_sample(
        path: &Path,
        track: &RtmdTrackInfo,
        frame_idx: usize,
    ) -> Result<RtmdSample, SonyError> {
        let mut f = File::open(path)?;
        read_rtmd_from_file(&mut f, track, frame_idx)
    }
}

#[derive(Default)]
struct WalkCtx {
    boxes: Vec<Mp4BoxInfo>,
    major_brand: String,
    compatible_brands: Vec<String>,
    sony_prof: Option<SonyProfBox>,
    embedded_nrtm: Option<NonRealTimeMeta>,
    current_hdlr: Option<String>,
    current_stsz: Option<(u32, u32)>,
    current_stco: Vec<u64>,
    current_stsc: Vec<(u32, u32, u32)>,
    rtmd_track: Option<RtmdTrackInfo>,
}

fn read_exact_at(f: &mut File, offset: u64, len: usize) -> Result<Vec<u8>, SonyError> {
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf)?;
    Ok(buf)
}

fn walk_boxes(
    f: &mut File,
    start: u64,
    end: u64,
    depth: usize,
    ctx: &mut WalkCtx,
) -> Result<(), SonyError> {
    let mut pos = start;
    while pos + 8 <= end {
        let hdr = read_exact_at(f, pos, 8)?;
        let sz32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let box_type = String::from_utf8_lossy(&hdr[4..8]).into_owned();
        let (size, hdr_len) = if sz32 == 1 {
            if pos + 16 > end {
                break;
            }
            let ext = read_exact_at(f, pos + 8, 8)?;
            (u64::from_be_bytes(ext.try_into().unwrap()), 16u64)
        } else if sz32 == 0 {
            (end - pos, 8u64)
        } else {
            (u64::from(sz32), 8u64)
        };
        if size < hdr_len || pos + size > end {
            break;
        }
        let body_off = pos + hdr_len;
        let body_len = size - hdr_len;
        let mut summary = String::new();

        match box_type.as_str() {
            "ftyp" if body_len <= 1024 => {
                let b = read_exact_at(f, body_off, body_len as usize)?;
                let (major, compat) = Mp4Metadata::parse_ftyp(&b);
                summary = format!("major={major} compat={}", compat.join(","));
                ctx.major_brand = major;
                ctx.compatible_brands = compat;
            }
            "uuid" if body_len >= 16 => {
                let u = read_exact_at(f, body_off, 16)?;
                let mut arr = [0u8; 16];
                arr.copy_from_slice(&u);
                if arr == PROF_UUID && body_len <= 65_536 {
                    summary = "Sony PROF".into();
                    let payload = read_exact_at(f, body_off + 16, (body_len - 16) as usize)?;
                    ctx.sony_prof = Some(parse_sony_prof(&payload));
                } else if arr == USMT_UUID {
                    summary = "Sony USMT".into();
                } else {
                    summary = format!("uuid={}", hex_compact(&arr));
                }
            }
            "hdlr" if body_len >= 12 => {
                let b = read_exact_at(f, body_off, body_len.min(64) as usize)?;
                let hdlr = String::from_utf8_lossy(&b[8..12]).into_owned();
                summary = format!("handler={hdlr}");
                ctx.current_hdlr = Some(hdlr);
            }
            "meta" if body_len <= 1_048_576 => {
                let b = read_exact_at(f, body_off, body_len as usize)?;
                if let Some(xml_start) = b.windows(5).position(|w| w == b"<?xml") {
                    let xml_bytes = &b[xml_start..];
                    let xml_end = xml_bytes
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(xml_bytes.len());
                    let xml_raw = String::from_utf8_lossy(&xml_bytes[..xml_end]);
                    let trimmed = if let Some(idx) = xml_raw.rfind('>') {
                        &xml_raw[..=idx]
                    } else {
                        &xml_raw
                    };
                    if let Ok(nrtm) = NonRealTimeMeta::parse_xml(trimmed) {
                        summary = format!("embedded nrtm ({} frames)", nrtm.duration_frames);
                        ctx.embedded_nrtm = Some(nrtm);
                    }
                }
            }
            "stsz" if body_len >= 12 => {
                let b = read_exact_at(f, body_off, 12)?;
                let sample_size = u32::from_be_bytes([b[4], b[5], b[6], b[7]]);
                let sample_count = u32::from_be_bytes([b[8], b[9], b[10], b[11]]);
                summary = format!("sample_size={sample_size} count={sample_count}");
                ctx.current_stsz = Some((sample_size, sample_count));
            }
            "stco" if body_len >= 8 && body_len <= 2_097_152 => {
                let b = read_exact_at(f, body_off, body_len as usize)?;
                let count = u32::from_be_bytes([b[4], b[5], b[6], b[7]]) as usize;
                let mut offsets = Vec::with_capacity(count.min((b.len() - 8) / 4));
                for i in 0..count {
                    let o = 8 + i * 4;
                    if o + 4 > b.len() {
                        break;
                    }
                    offsets.push(u64::from(u32::from_be_bytes([
                        b[o], b[o + 1], b[o + 2], b[o + 3],
                    ])));
                }
                summary = format!("chunks={}", offsets.len());
                ctx.current_stco = offsets;
            }
            "stsc" if body_len >= 8 && body_len <= 2_097_152 => {
                let b = read_exact_at(f, body_off, body_len as usize)?;
                let count = u32::from_be_bytes([b[4], b[5], b[6], b[7]]) as usize;
                let mut entries = Vec::with_capacity(count.min((b.len() - 8) / 12));
                for i in 0..count {
                    let o = 8 + i * 12;
                    if o + 12 > b.len() {
                        break;
                    }
                    entries.push((
                        u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]),
                        u32::from_be_bytes([b[o + 4], b[o + 5], b[o + 6], b[o + 7]]),
                        u32::from_be_bytes([b[o + 8], b[o + 9], b[o + 10], b[o + 11]]),
                    ));
                }
                summary = format!("entries={}", entries.len());
                ctx.current_stsc = entries;
            }
            _ => {}
        }

        ctx.boxes.push(Mp4BoxInfo {
            box_type: box_type.clone(),
            offset: pos,
            size,
            depth,
            summary,
        });

        if matches!(
            box_type.as_str(),
            "moov" | "trak" | "mdia" | "minf" | "stbl" | "udta" | "edts"
        ) {
            if box_type == "trak" {
                ctx.current_hdlr = None;
                ctx.current_stsz = None;
                ctx.current_stco.clear();
                ctx.current_stsc.clear();
            }
            walk_boxes(f, body_off, pos + size, depth + 1, ctx)?;
            if box_type == "trak"
                && ctx.current_hdlr.as_deref() == Some("meta")
                && let Some((sample_size, sample_count)) = ctx.current_stsz
                && sample_size > 0
                && !ctx.current_stco.is_empty()
            {
                ctx.rtmd_track = Some(RtmdTrackInfo {
                    sample_size,
                    sample_count,
                    chunk_offsets: ctx.current_stco.clone(),
                    samples_per_chunk: ctx.current_stsc.clone(),
                    sampled_frames: Vec::new(),
                });
            }
        }

        pos += size;
    }
    Ok(())
}

fn parse_sony_prof(payload: &[u8]) -> SonyProfBox {
    let mut prof = SonyProfBox {
        video_fourcc: None,
        video_width: None,
        video_height: None,
        video_bitrate: None,
        audio_fourcc: None,
        audio_sample_rate: None,
        audio_channels: None,
    };
    if payload.len() < 8 {
        return prof;
    }
    let mut p = 8usize;
    while p + 8 <= payload.len() {
        let len = u32::from_be_bytes([payload[p], payload[p + 1], payload[p + 2], payload[p + 3]])
            as usize;
        if len < 8 || p + len > payload.len() {
            break;
        }
        let tag = &payload[p + 4..p + 8];
        let b = &payload[p..p + len];
        if tag == b"VPRF" && b.len() >= 48 {
            prof.video_fourcc = Some(String::from_utf8_lossy(&b[16..20]).into_owned());
            prof.video_bitrate = Some(u32::from_be_bytes([b[28], b[29], b[30], b[31]]));
            prof.video_width = Some(u16::from_be_bytes([b[44], b[45]]));
            prof.video_height = Some(u16::from_be_bytes([b[46], b[47]]));
        } else if tag == b"APRF" && b.len() >= 44 {
            prof.audio_fourcc = Some(
                String::from_utf8_lossy(&b[16..20])
                    .trim_end_matches('\0')
                    .to_string(),
            );
            prof.audio_sample_rate = Some(u32::from_be_bytes([b[36], b[37], b[38], b[39]]));
            prof.audio_channels = Some(u32::from_be_bytes([b[40], b[41], b[42], b[43]]));
        }
        p += len;
    }
    prof
}

fn read_rtmd_from_file(
    f: &mut File,
    track: &RtmdTrackInfo,
    frame_idx: usize,
) -> Result<RtmdSample, SonyError> {
    if frame_idx >= track.sample_count as usize {
        return Err(SonyError::InvalidFormat(format!(
            "rtmd frame index {frame_idx} out of range {}",
            track.sample_count
        )));
    }
    let file_offset = resolve_sample_offset(track, frame_idx)?;
    let data = read_exact_at(f, file_offset, track.sample_size as usize)?;
    let packets = parse_klv_packets(&data);
    Ok(RtmdSample {
        frame_index: frame_idx,
        file_offset,
        size: track.sample_size,
        packets,
    })
}

fn resolve_sample_offset(track: &RtmdTrackInfo, sample_idx: usize) -> Result<u64, SonyError> {
    if track.samples_per_chunk.is_empty() {
        let chunk_off = *track.chunk_offsets.first().ok_or_else(|| {
            SonyError::InvalidFormat("empty stco for rtmd track".into())
        })?;
        return Ok(chunk_off + (sample_idx as u64) * u64::from(track.sample_size));
    }
    let mut cur_sample = 0usize;
    let total_chunks = track.chunk_offsets.len();
    for c in 0..total_chunks {
        let chunk_num = (c + 1) as u32;
        let spc = track
            .samples_per_chunk
            .iter()
            .rev()
            .find(|(first, _, _)| *first <= chunk_num)
            .map(|(_, n, _)| *n as usize)
            .unwrap_or(1);
        if sample_idx < cur_sample + spc {
            let within = sample_idx - cur_sample;
            return Ok(track.chunk_offsets[c] + (within as u64) * u64::from(track.sample_size));
        }
        cur_sample += spc;
    }
    Err(SonyError::InvalidFormat(format!(
        "could not map rtmd sample {sample_idx}"
    )))
}

fn parse_klv_packets(data: &[u8]) -> Vec<KlvPacket> {
    let mut packets = Vec::new();
    // Sony rtmd starts with a 28-byte header; locate SMPTE UL prefix 06 0e 2b 34
    let mut p = data
        .windows(4)
        .position(|w| w == [0x06, 0x0e, 0x2b, 0x34])
        .unwrap_or(data.len());
    while p + 17 <= data.len() {
        if data[p..p + 4] != [0x06, 0x0e, 0x2b, 0x34] {
            break;
        }
        let key_hex = hex_compact(&data[p..p + 16]);
        p += 16;
        let (len, consumed) = read_ber_len(&data[p..]);
        p += consumed;
        if p + len > data.len() {
            break;
        }
        let val = &data[p..p + len];
        let mut items = Vec::new();
        let mut q = 0usize;
        while q + 4 <= val.len() {
            let tag = u16::from_be_bytes([val[q], val[q + 1]]);
            let tlen = u16::from_be_bytes([val[q + 2], val[q + 3]]) as usize;
            q += 4;
            if q + tlen > val.len() {
                break;
            }
            items.push(KlvTagValue {
                tag,
                value: val[q..q + tlen].to_vec(),
            });
            q += tlen;
        }
        packets.push(KlvPacket {
            key_hex,
            length: len,
            items,
        });
        p += len;
    }
    packets
}

fn read_ber_len(buf: &[u8]) -> (usize, usize) {
    if buf.is_empty() {
        return (0, 0);
    }
    let first = buf[0];
    if (first & 0x80) == 0 {
        return (first as usize, 1);
    }
    let count = (first & 0x7f) as usize;
    if count == 0 || 1 + count > buf.len() {
        return (0, 1);
    }
    let mut val = 0usize;
    for &b in &buf[1..1 + count] {
        val = (val << 8) | b as usize;
    }
    (val, 1 + count)
}

fn hex_compact(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_ftyp() {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"XAVC");
        payload.extend_from_slice(&1u32.to_be_bytes());
        payload.extend_from_slice(b"XAVCmp42iso2");
        let (major, compat) = Mp4Metadata::parse_ftyp(&payload);
        assert_eq!(major, "XAVC");
        assert_eq!(compat, vec!["XAVC", "mp42", "iso2"]);
    }

    #[test]
    fn parses_real_card_c0001_mp4() {
        let path = Path::new(r"D:\PRIVATE\M4ROOT\CLIP\C0001.MP4");
        if !path.exists() {
            return;
        }
        let meta = Mp4Metadata::open(path).expect("parse C0001.MP4");
        assert_eq!(meta.major_brand, "XAVC");
        assert!(meta.boxes.iter().any(|b| b.box_type == "ftyp"));
        assert!(meta.boxes.iter().any(|b| b.box_type == "moov"));
        assert!(meta.boxes.iter().any(|b| b.box_type == "mdat"));
        assert!(meta.boxes.iter().any(|b| b.box_type == "meta"));

        let prof = meta.sony_prof.as_ref().expect("Sony PROF UUID box");
        assert_eq!(prof.video_fourcc.as_deref(), Some("avc1"));
        assert_eq!(prof.video_width, Some(1920));
        assert_eq!(prof.video_height, Some(1080));
        assert_eq!(prof.audio_fourcc.as_deref(), Some("twos"));
        assert_eq!(prof.audio_sample_rate, Some(48000));
        assert_eq!(prof.audio_channels, Some(2));

        let nrtm = meta.embedded_nrtm.as_ref().expect("embedded nrtm XML");
        assert_eq!(nrtm.duration_frames, 1920);
        assert_eq!(nrtm.model_name, "ILCE-6400");

        let rtmd = meta.rtmd_track.as_ref().expect("rtmd track");
        assert_eq!(rtmd.sample_size, 1024);
        assert_eq!(rtmd.sample_count, 1920);
        assert_eq!(rtmd.chunk_offsets.len(), 64);
        assert!(!rtmd.sampled_frames.is_empty());
        assert!(!rtmd.sampled_frames[0].packets.is_empty());
        assert!(!rtmd.sampled_frames[0].packets[0].items.is_empty());

        // On-demand read of mid frame
        let mid = Mp4Metadata::read_rtmd_sample(path, rtmd, 960).expect("read mid rtmd frame");
        assert_eq!(mid.frame_index, 960);
        assert_eq!(mid.size, 1024);
        assert!(!mid.packets.is_empty());
    }
}
