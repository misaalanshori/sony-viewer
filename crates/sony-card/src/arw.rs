use std::path::Path;

use crate::types::SonyError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedRgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbHistogram {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub luma: [u32; 256],
    pub max_count: u32,
}

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

impl RgbHistogram {
    pub fn from_rgba(rgba: &[u8]) -> Self {
        let mut r = [0u32; 256];
        let mut g = [0u32; 256];
        let mut b = [0u32; 256];
        let mut luma = [0u32; 256];
        for px in rgba.as_chunks::<4>().0 {
            let rv = px[0];
            let gv = px[1];
            let bv = px[2];
            r[rv as usize] += 1;
            g[gv as usize] += 1;
            b[bv as usize] += 1;
            let y = ((u32::from(rv) * 77 + u32::from(gv) * 150 + u32::from(bv) * 29) >> 8) as usize;
            luma[y.min(255)] += 1;
        }
        let max_count = r
            .iter()
            .chain(g.iter())
            .chain(b.iter())
            .chain(luma.iter())
            .copied()
            .max()
            .unwrap_or(0);
        Self {
            r,
            g,
            b,
            luma,
            max_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SonyMakerNote {
    pub tags: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WbPreset {
    pub name: &'static str,
    pub rggb: [u16; 4],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SonyLensProfile {
    pub vignetting_knots: Vec<i16>,
    pub ca_red_knots: Vec<i16>,
    pub ca_blue_knots: Vec<i16>,
    pub distortion_knots: Vec<i16>,
}

impl SonyLensProfile {
    pub fn is_empty(&self) -> bool {
        self.vignetting_knots.is_empty()
            && self.ca_red_knots.is_empty()
            && self.ca_blue_knots.is_empty()
            && self.distortion_knots.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SonyToneCurveLut {
    pub input: Vec<i32>,
    pub output: Vec<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SonyRawProfileData {
    pub color_matrix: Option<[i16; 9]>,
    pub wb_presets: Vec<WbPreset>,
    pub tone_lut: Option<SonyToneCurveLut>,
    pub lens_profile: SonyLensProfile,
    pub creative_style: Option<String>,
    pub dro_mode: Option<u32>,
}

/// Safe pure-Rust implementation of Sony's SR2DataIFD LFSR stream cipher.
pub fn sony_decrypt(buf: &[u8], mut key: u32) -> Vec<u8> {
    let mut pad = [0u32; 128];
    for slot in pad.iter_mut().take(4) {
        key = key.wrapping_mul(48_828_125).wrapping_add(1);
        *slot = key;
    }
    pad[3] = (pad[3] << 1) | ((pad[0] ^ pad[2]) >> 31);
    for p in 4..127 {
        pad[p] = ((pad[p - 4] ^ pad[p - 2]) << 1) | ((pad[p - 3] ^ pad[p - 1]) >> 31);
    }
    for slot in pad.iter_mut().take(127) {
        *slot = slot.swap_bytes();
    }
    let mut out = buf.to_vec();
    let mut p = 127usize;
    let mut i = 0usize;
    while i + 4 <= out.len() {
        pad[p & 127] = pad[(p + 1) & 127] ^ pad[(p + 65) & 127];
        let w = u32::from_le_bytes([out[i], out[i + 1], out[i + 2], out[i + 3]]) ^ pad[p & 127];
        let wb = w.to_le_bytes();
        out[i..i + 4].copy_from_slice(&wb);
        p += 1;
        i += 4;
    }
    out
}

#[derive(Debug, Clone)]
pub struct ArwMetadata {
    pub make: String,
    pub model: String,
    pub software: String,
    pub orientation: u16,
    pub date_time: String,
    pub date_time_original: String,
    pub offset_time_original: String,
    pub artist: String,
    pub copyright: String,
    pub exposure_time: String,
    pub f_number: String,
    pub iso: Option<u32>,
    pub exposure_program: Option<u16>,
    pub exposure_bias: String,
    pub metering_mode: Option<u16>,
    pub flash: Option<u16>,
    pub focal_length: String,
    pub focal_length_35mm: Option<u16>,
    pub lens_model: String,
    pub white_balance_mode: Option<u16>,
    pub xmp_rating: Option<i32>,
    pub xmp_raw: Option<String>,
    // SubIFD0 RAW geometry & decoding parameters
    pub raw_width: u32,
    pub raw_height: u32,
    pub crop_origin: (u32, u32),
    pub crop_size: (u32, u32),
    pub bits_per_sample: u16,
    pub compression: u16,
    pub strip_offset: u64,
    pub strip_byte_count: u64,
    pub tone_curve: [u16; 4],
    pub black_level: [u16; 4],
    pub white_level: u32,
    pub wb_rggb_levels: [u16; 4],
    pub cfa_pattern: [u8; 4],
    // Embedded JPEGs
    pub preview_jpeg_offset: u64,
    pub preview_jpeg_len: u64,
    pub thumb_jpeg_offset: u64,
    pub thumb_jpeg_len: u64,
    pub maker_note: SonyMakerNote,
    pub raw_profile: SonyRawProfileData,
}

impl ArwMetadata {
    pub fn open(path: &Path) -> Result<Self, SonyError> {
        let mut f = File::open(path)?;
        let len = f.seek(SeekFrom::End(0))? as usize;
        f.seek(SeekFrom::Start(0))?;
        let read_len = len.min(1024 * 1024);
        let mut buf = vec![0u8; read_len];
        f.read_exact(&mut buf)?;
        Self::parse_bytes(&buf)
    }

    pub fn parse_bytes(data: &[u8]) -> Result<Self, SonyError> {
        if data.len() < 8 {
            return Err(SonyError::Truncated {
                offset: 0,
                expected: 8,
                actual: data.len(),
            });
        }
        let le = match &data[0..2] {
            b"II" => true,
            b"MM" => false,
            _ => {
                return Err(SonyError::InvalidFormat(
                    "invalid TIFF byte order marker".into(),
                ));
            }
        };
        let magic = r_u16(data, 2, le);
        if magic != 42 {
            return Err(SonyError::InvalidFormat(format!(
                "unexpected TIFF magic {magic}"
            )));
        }
        let ifd0_off = r_u32(data, 4, le) as usize;
        let (ifd0, ifd1_off) = read_ifd(data, ifd0_off, le)?;

        let make = ifd_ascii(&ifd0, data, 0x010f).trim().to_string();
        let model = ifd_ascii(&ifd0, data, 0x0110).trim().to_string();
        let software = ifd_ascii(&ifd0, data, 0x0131).trim().to_string();
        let orientation = ifd_u32(&ifd0, data, 0x0112, le).unwrap_or(1) as u16;
        let date_time = ifd_ascii(&ifd0, data, 0x0132).trim().to_string();
        let artist = ifd_ascii(&ifd0, data, 0x013b).trim().to_string();
        let copyright = ifd_ascii(&ifd0, data, 0x8298).trim().to_string();
        let preview_jpeg_offset = u64::from(ifd_u32(&ifd0, data, 0x0201, le).unwrap_or(0));
        let preview_jpeg_len = u64::from(ifd_u32(&ifd0, data, 0x0202, le).unwrap_or(0));

        let xmp_raw = ifd0.get(&0x02bc).and_then(|e| {
            let s = e.slice(data);
            let nul = s.iter().position(|&b| b == 0).unwrap_or(s.len());
            let txt = String::from_utf8_lossy(&s[..nul]).trim().to_string();
            (!txt.is_empty()).then_some(txt)
        });
        let xmp_rating = xmp_raw.as_deref().and_then(parse_xmp_rating);

        let mut thumb_jpeg_offset = 0u64;
        let mut thumb_jpeg_len = 0u64;
        if ifd1_off != 0
            && let Ok((ifd1, _)) = read_ifd(data, ifd1_off, le)
        {
            thumb_jpeg_offset = u64::from(ifd_u32(&ifd1, data, 0x0201, le).unwrap_or(0));
            thumb_jpeg_len = u64::from(ifd_u32(&ifd1, data, 0x0202, le).unwrap_or(0));
        }

        let mut exposure_time = String::new();
        let mut f_number = String::new();
        let mut iso = None;
        let mut exposure_program = None;
        let mut exposure_bias = String::new();
        let mut metering_mode = None;
        let mut flash = None;
        let mut focal_length = String::new();
        let mut focal_length_35mm = None;
        let mut lens_model = String::new();
        let mut white_balance_mode = None;
        let mut date_time_original = String::new();
        let mut offset_time_original = String::new();
        let mut maker_note = SonyMakerNote { tags: Vec::new() };

        if let Some(exif_off) = ifd_u32(&ifd0, data, 0x8769, le)
            && let Ok((exif, _)) = read_ifd(data, exif_off as usize, le)
        {
            if let Some((n, d)) = ifd_urational(&exif, data, 0x829a, le) {
                exposure_time = format_shutter(n, d);
            }
            if let Some((n, d)) = ifd_urational(&exif, data, 0x829d, le)
                && d > 0
            {
                let v = f64::from(n) / f64::from(d);
                f_number = format!("f/{v:.1}");
            }
            exposure_program = ifd_u32(&exif, data, 0x8822, le).map(|v| v as u16);
            iso = ifd_u32(&exif, data, 0x8827, le).or_else(|| ifd_u32(&exif, data, 0x8832, le));
            date_time_original = ifd_ascii(&exif, data, 0x9003).trim().to_string();
            offset_time_original = ifd_ascii(&exif, data, 0x9011).trim().to_string();
            if let Some((n, d)) = ifd_srational(&exif, data, 0x9204, le)
                && d != 0
            {
                let v = f64::from(n) / f64::from(d);
                exposure_bias = format!("{v:+.1} EV");
            }
            metering_mode = ifd_u32(&exif, data, 0x9207, le).map(|v| v as u16);
            flash = ifd_u32(&exif, data, 0x9209, le).map(|v| v as u16);
            if let Some((n, d)) = ifd_urational(&exif, data, 0x920a, le)
                && d > 0
            {
                let v = f64::from(n) / f64::from(d);
                focal_length = format!("{v:.0} mm");
            }
            focal_length_35mm = ifd_u32(&exif, data, 0xa405, le).map(|v| v as u16);
            lens_model = ifd_ascii(&exif, data, 0xa434).trim().to_string();
            white_balance_mode = ifd_u32(&exif, data, 0xa403, le).map(|v| v as u16);

            if let Some(mn_entry) = exif.get(&0x927c) {
                maker_note = parse_sony_makernote(data, mn_entry, le);
            }
        }

        let mut raw_width = 0u32;
        let mut raw_height = 0u32;
        let mut crop_origin = (0u32, 0u32);
        let mut crop_size = (0u32, 0u32);
        let mut bits_per_sample = 14u16;
        let mut compression = 0u16;
        let mut strip_offset = 0u64;
        let mut strip_byte_count = 0u64;
        let mut tone_curve = [0u16; 4];
        let mut black_level = [512u16; 4];
        let mut white_level = 16383u32;
        let mut wb_rggb_levels = [0u16; 4];
        let mut cfa_pattern = [0u8, 1, 1, 2];
        let mut raw_profile = SonyRawProfileData::default();

        if let Some(sub_off) = ifd_u32(&ifd0, data, 0x014a, le)
            && let Ok((sub, _)) = read_ifd(data, sub_off as usize, le)
        {
            raw_width = ifd_u32(&sub, data, 0x0100, le).unwrap_or(0);
            raw_height = ifd_u32(&sub, data, 0x0101, le).unwrap_or(0);
            bits_per_sample = ifd_u32(&sub, data, 0x0102, le).unwrap_or(14) as u16;
            compression = ifd_u32(&sub, data, 0x0103, le).unwrap_or(0) as u16;
            strip_offset = u64::from(ifd_u32(&sub, data, 0x0111, le).unwrap_or(0));
            strip_byte_count = u64::from(ifd_u32(&sub, data, 0x0117, le).unwrap_or(0));
            white_level = ifd_u32(&sub, data, 0xc61d, le).unwrap_or(16383);
            let tc = ifd_u16_vec(&sub, data, 0x7010, le);
            if tc.len() >= 4 {
                tone_curve = [tc[0], tc[1], tc[2], tc[3]];
            }
            let bl = ifd_u16_vec(&sub, data, 0x7310, le);
            if bl.len() >= 4 {
                black_level = [bl[0], bl[1], bl[2], bl[3]];
            }
            let wb = ifd_u16_vec(&sub, data, 0x7313, le);
            if wb.len() >= 4 {
                wb_rggb_levels = [wb[0], wb[1], wb[2], wb[3]];
            }
            if let Some(cfa) = sub.get(&0x828e) {
                let s = cfa.slice(data);
                if s.len() >= 4 {
                    cfa_pattern = [s[0], s[1], s[2], s[3]];
                }
            }
            let co = ifd_u32_vec(&sub, data, 0xc61f, le);
            if co.len() >= 2 {
                crop_origin = (co[0], co[1]);
            }
            let cs = ifd_u32_vec(&sub, data, 0xc620, le);
            if cs.len() >= 2 {
                crop_size = (cs[0], cs[1]);
            }
            if crop_size == (0, 0) {
                crop_size = (raw_width, raw_height);
            }

            // Embedded optical lens correction curves (first i16 is active knot count).
            let vig = ifd_i16_vec(&sub, data, 0x7032, le);
            if let Some(&n) = vig.first() {
                let n = (n.max(0) as usize).min(vig.len().saturating_sub(1));
                if n > 0 {
                    raw_profile.lens_profile.vignetting_knots = vig[1..1 + n].to_vec();
                }
            }
            let ca = ifd_i16_vec(&sub, data, 0x7035, le);
            if let Some(&n) = ca.first() {
                let n = (n.max(0) as usize).min(ca.len().saturating_sub(1));
                let half = n / 2;
                if half > 0 {
                    raw_profile.lens_profile.ca_red_knots = ca[1..1 + half].to_vec();
                    raw_profile.lens_profile.ca_blue_knots = ca[1 + half..1 + 2 * half].to_vec();
                }
            }
            let dist = ifd_i16_vec(&sub, data, 0x7037, le);
            if let Some(&n) = dist.first() {
                let n = (n.max(0) as usize).min(dist.len().saturating_sub(1));
                if n > 0 {
                    raw_profile.lens_profile.distortion_knots = dist[1..1 + n].to_vec();
                }
            }
        }

        // CreativeStyle & DRO mode from MakerNote tags.
        for (name, val) in &maker_note.tags {
            if name == "CreativeStyle" && !val.trim().is_empty() {
                raw_profile.creative_style = Some(val.trim().to_string());
            } else if name == "DynamicRangeOptimizer"
                && let Ok(v) = val.trim().parse::<u32>()
            {
                raw_profile.dro_mode = Some(v);
            }
        }

        // Decrypt SR2DataIFD via IFD0 tag 0xc634 (DNGPrivateData -> SR2SubIFD, stored as 4-byte BYTE offset).
        if let Some(sr2_off) = ifd0.get(&0xc634).map(|e| e.raw_val)
            && let Ok((sr2, _)) = read_ifd(data, sr2_off as usize, le)
            && let (Some(data_off), Some(data_len)) =
                (ifd_u32(&sr2, data, 0x7200, le), ifd_u32(&sr2, data, 0x7201, le))
            && let Some(key_entry) = sr2.get(&0x7221)
        {
            let doff = data_off as usize;
            let dlen = data_len as usize;
            let key = key_entry.raw_val;
            if dlen >= 6 && doff.checked_add(dlen).is_some_and(|end| end <= data.len()) {
                let dec = sony_decrypt(&data[doff..doff + dlen], key);
                let mut full = data[..doff + dlen].to_vec();
                full[doff..doff + dlen].copy_from_slice(&dec);
                if let Ok((sdata, _)) = read_ifd(&full, doff, le) {
                    let cm = ifd_i16_vec(&sdata, &full, 0x7800, le);
                    if cm.len() >= 9 {
                        let mut m = [0i16; 9];
                        m.copy_from_slice(&cm[..9]);
                        raw_profile.color_matrix = Some(m);
                    }
                    let lx = ifd_i32_vec(&sdata, &full, 0x7805, le);
                    let ly = ifd_i32_vec(&sdata, &full, 0x7806, le);
                    let pair_len = lx.len().min(ly.len());
                    let mut input = Vec::new();
                    let mut output = Vec::new();
                    for idx in 0..pair_len {
                        if lx[idx] > 0 && ly[idx] >= 0 {
                            input.push(lx[idx]);
                            output.push(ly[idx]);
                        } else {
                            break;
                        }
                    }
                    if input.len() >= 8 {
                        raw_profile.tone_lut = Some(SonyToneCurveLut { input, output });
                    }
                    let presets: &[(u16, &'static str)] = &[
                        (0x7820, "Daylight"),
                        (0x7821, "Cloudy"),
                        (0x7825, "Shade"),
                        (0x7822, "Tungsten"),
                        (0x7824, "Fluorescent"),
                        (0x7823, "Flash"),
                    ];
                    for &(tag, label) in presets {
                        let vals = ifd_i16_vec(&sdata, &full, tag, le);
                        if vals.len() >= 3 && vals[0] > 0 && vals[1] > 0 && vals[2] > 0 {
                            raw_profile.wb_presets.push(WbPreset {
                                name: label,
                                rggb: [
                                    vals[0] as u16,
                                    vals[1] as u16,
                                    vals[1] as u16,
                                    vals[2] as u16,
                                ],
                            });
                        }
                    }
                }
            }
        }

        Ok(Self {
            make,
            model,
            software,
            orientation,
            date_time,
            date_time_original,
            offset_time_original,
            artist,
            copyright,
            exposure_time,
            f_number,
            iso,
            exposure_program,
            exposure_bias,
            metering_mode,
            flash,
            focal_length,
            focal_length_35mm,
            lens_model,
            white_balance_mode,
            xmp_rating,
            xmp_raw,
            raw_width,
            raw_height,
            crop_origin,
            crop_size,
            bits_per_sample,
            compression,
            strip_offset,
            strip_byte_count,
            tone_curve,
            black_level,
            white_level,
            wb_rggb_levels,
            cfa_pattern,
            preview_jpeg_offset,
            preview_jpeg_len,
            thumb_jpeg_offset,
            thumb_jpeg_len,
            maker_note,
            raw_profile,
        })
    }

    pub fn read_thumb_jpeg(&self, path: &Path) -> Result<Vec<u8>, SonyError> {
        read_file_range(path, self.thumb_jpeg_offset, self.thumb_jpeg_len)
    }

    pub fn read_preview_jpeg(&self, path: &Path) -> Result<Vec<u8>, SonyError> {
        read_file_range(path, self.preview_jpeg_offset, self.preview_jpeg_len)
    }

    pub fn decode_thumb_rgba(&self, path: &Path) -> Result<DecodedRgba, SonyError> {
        let jpg = self.read_thumb_jpeg(path)?;
        let img = decode_jpeg_rgba(&jpg)?;
        Ok(apply_exif_orientation(img, self.orientation))
    }

    pub fn decode_preview_rgba(&self, path: &Path) -> Result<DecodedRgba, SonyError> {
        let jpg = self.read_preview_jpeg(path)?;
        let img = decode_jpeg_rgba(&jpg)?;
        Ok(apply_exif_orientation(img, self.orientation))
    }
}

pub fn decode_jpeg_rgba(jpeg_bytes: &[u8]) -> Result<DecodedRgba, SonyError> {
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(jpeg_bytes, opts);
    let pixels = decoder
        .decode()
        .map_err(|e| SonyError::Jpeg(format!("{e:?}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| SonyError::Jpeg("missing decoded JPEG dimensions".into()))?;
    Ok(DecodedRgba {
        width: u32::from(info.width),
        height: u32::from(info.height),
        pixels,
    })
}

pub fn apply_exif_orientation(img: DecodedRgba, orientation: u16) -> DecodedRgba {
    let (w, h) = (img.width as usize, img.height as usize);
    let src = &img.pixels;
    match orientation {
        3 => {
            // 180°
            let mut out = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 4;
                    let d = ((h - 1 - y) * w + (w - 1 - x)) * 4;
                    out[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
            DecodedRgba {
                width: img.width,
                height: img.height,
                pixels: out,
            }
        }
        6 => {
            // 90° CW
            let mut out = vec![0u8; w * h * 4];
            let nw = h;
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 4;
                    let nx = h - 1 - y;
                    let ny = x;
                    let d = (ny * nw + nx) * 4;
                    out[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
            DecodedRgba {
                width: img.height,
                height: img.width,
                pixels: out,
            }
        }
        8 => {
            // 270° CW (90° CCW)
            let mut out = vec![0u8; w * h * 4];
            let nw = h;
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 4;
                    let nx = y;
                    let ny = w - 1 - x;
                    let d = (ny * nw + nx) * 4;
                    out[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
            DecodedRgba {
                width: img.height,
                height: img.width,
                pixels: out,
            }
        }
        _ => img,
    }
}

fn read_file_range(path: &Path, offset: u64, len: u64) -> Result<Vec<u8>, SonyError> {
    if len == 0 {
        return Err(SonyError::InvalidFormat("empty embedded JPEG range".into()));
    }
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len as usize];
    f.read_exact(&mut buf)?;
    Ok(buf)
}

#[derive(Clone, Copy)]
struct IfdEntry {
    typ: u16,
    count: u32,
    val_off: usize,
    raw_val: u32,
}

impl IfdEntry {
    fn byte_len(&self) -> usize {
        let sz = match self.typ {
            1 | 2 | 6 | 7 => 1usize,
            3 | 8 => 2usize,
            4 | 9 | 11 => 4usize,
            5 | 10 | 12 => 8usize,
            _ => 1usize,
        };
        sz.saturating_mul(self.count as usize)
    }

    fn slice<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        let bl = self.byte_len();
        let start = if bl <= 4 {
            self.val_off
        } else {
            self.raw_val as usize
        };
        let end = start.saturating_add(bl).min(data.len());
        if start >= end {
            &[]
        } else {
            &data[start..end]
        }
    }
}

fn read_ifd(
    data: &[u8],
    off: usize,
    le: bool,
) -> Result<(std::collections::BTreeMap<u16, IfdEntry>, usize), SonyError> {
    if off + 2 > data.len() {
        return Err(SonyError::Truncated {
            offset: off,
            expected: 2,
            actual: data.len().saturating_sub(off),
        });
    }
    let count = r_u16(data, off, le) as usize;
    let mut map = std::collections::BTreeMap::new();
    for i in 0..count {
        let eoff = off + 2 + i * 12;
        if eoff + 12 > data.len() {
            break;
        }
        let tag = r_u16(data, eoff, le);
        let typ = r_u16(data, eoff + 2, le);
        let cnt = r_u32(data, eoff + 4, le);
        let raw_val = r_u32(data, eoff + 8, le);
        map.insert(
            tag,
            IfdEntry {
                typ,
                count: cnt,
                val_off: eoff + 8,
                raw_val,
            },
        );
    }
    let next_pos = off + 2 + count * 12;
    let next_ifd = if next_pos + 4 <= data.len() {
        r_u32(data, next_pos, le) as usize
    } else {
        0
    };
    Ok((map, next_ifd))
}

fn ifd_ascii(map: &std::collections::BTreeMap<u16, IfdEntry>, data: &[u8], tag: u16) -> String {
    let Some(e) = map.get(&tag) else {
        return String::new();
    };
    let s = e.slice(data);
    let nul = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..nul]).into_owned()
}

fn ifd_u32(
    map: &std::collections::BTreeMap<u16, IfdEntry>,
    data: &[u8],
    tag: u16,
    le: bool,
) -> Option<u32> {
    let e = map.get(&tag)?;
    let s = e.slice(data);
    match e.typ {
        3 if s.len() >= 2 => Some(u32::from(r_u16(s, 0, le))),
        4 if s.len() >= 4 => Some(r_u32(s, 0, le)),
        _ => None,
    }
}

fn ifd_u16_vec(
    map: &std::collections::BTreeMap<u16, IfdEntry>,
    data: &[u8],
    tag: u16,
    le: bool,
) -> Vec<u16> {
    let Some(e) = map.get(&tag) else {
        return Vec::new();
    };
    let s = e.slice(data);
    let mut out = Vec::new();
    let stride = if e.typ == 3 || e.typ == 8 { 2 } else { 4 };
    let mut p = 0;
    while p + stride <= s.len() {
        let v = if stride == 2 {
            r_u16(s, p, le)
        } else {
            r_u32(s, p, le) as u16
        };
        out.push(v);
        p += stride;
    }
    out
}

fn ifd_i16_vec(
    map: &std::collections::BTreeMap<u16, IfdEntry>,
    data: &[u8],
    tag: u16,
    le: bool,
) -> Vec<i16> {
    let Some(e) = map.get(&tag) else {
        return Vec::new();
    };
    let s = e.slice(data);
    let mut out = Vec::new();
    let stride = if e.typ == 3 || e.typ == 8 { 2 } else { 4 };
    let mut p = 0;
    while p + stride <= s.len() {
        let v = if stride == 2 {
            r_u16(s, p, le) as i16
        } else {
            r_u32(s, p, le) as i16
        };
        out.push(v);
        p += stride;
    }
    out
}

fn ifd_i32_vec(
    map: &std::collections::BTreeMap<u16, IfdEntry>,
    data: &[u8],
    tag: u16,
    le: bool,
) -> Vec<i32> {
    let Some(e) = map.get(&tag) else {
        return Vec::new();
    };
    let s = e.slice(data);
    let mut out = Vec::new();
    let mut p = 0;
    while p + 4 <= s.len() {
        out.push(r_u32(s, p, le) as i32);
        p += 4;
    }
    out
}

fn ifd_u32_vec(
    map: &std::collections::BTreeMap<u16, IfdEntry>,
    data: &[u8],
    tag: u16,
    le: bool,
) -> Vec<u32> {
    let Some(e) = map.get(&tag) else {
        return Vec::new();
    };
    let s = e.slice(data);
    let mut out = Vec::new();
    let stride = if e.typ == 3 || e.typ == 8 { 2 } else { 4 };
    let mut p = 0;
    while p + stride <= s.len() {
        let v = if stride == 2 {
            u32::from(r_u16(s, p, le))
        } else {
            r_u32(s, p, le)
        };
        out.push(v);
        p += stride;
    }
    out
}

fn ifd_urational(
    map: &std::collections::BTreeMap<u16, IfdEntry>,
    data: &[u8],
    tag: u16,
    le: bool,
) -> Option<(u32, u32)> {
    let s = map.get(&tag)?.slice(data);
    if s.len() < 8 {
        return None;
    }
    Some((r_u32(s, 0, le), r_u32(s, 4, le)))
}

fn ifd_srational(
    map: &std::collections::BTreeMap<u16, IfdEntry>,
    data: &[u8],
    tag: u16,
    le: bool,
) -> Option<(i32, i32)> {
    let s = map.get(&tag)?.slice(data);
    if s.len() < 8 {
        return None;
    }
    Some((r_u32(s, 0, le) as i32, r_u32(s, 4, le) as i32))
}

fn format_shutter(n: u32, d: u32) -> String {
    if d == 0 || n == 0 {
        return "0".into();
    }
    if n < d {
        let denom = (f64::from(d) / f64::from(n)).round() as u32;
        format!("1/{denom}")
    } else {
        let secs = f64::from(n) / f64::from(d);
        if (secs - secs.round()).abs() < 0.05 {
            format!("{:.0}s", secs.round())
        } else {
            format!("{secs:.1}s")
        }
    }
}

fn parse_xmp_rating(xmp: &str) -> Option<i32> {
    let doc = roxmltree::Document::parse(xmp).ok()?;
    for node in doc.descendants().filter(|n| n.is_element()) {
        if node.tag_name().name() == "Rating"
            && let Some(txt) = node.text()
            && let Ok(v) = txt.trim().parse::<i32>()
        {
            return Some(v);
        }
    }
    None
}

fn parse_sony_makernote(data: &[u8], entry: &IfdEntry, le: bool) -> SonyMakerNote {
    let off = entry.raw_val as usize;
    let Ok((mn, _)) = read_ifd(data, off, le) else {
        return SonyMakerNote { tags: Vec::new() };
    };
    let mut tags = Vec::new();
    let known: &[(u16, &str)] = &[
        (0x0102, "ImageQuality"),
        (0x0104, "FlashExposureComp"),
        (0x0115, "WhiteBalance"),
        (0xb020, "CreativeStyle"),
        (0xb021, "ColorTemperature"),
        (0xb025, "DynamicRangeOptimizer"),
        (0xb026, "ImageStabilization"),
        (0xb029, "ColorMode"),
        (0xb02b, "FullImageSize"),
        (0xb02c, "PreviewImageSize"),
        (0xb041, "ExposureMode"),
        (0xb042, "FocusMode"),
        (0xb043, "AFAreaMode"),
        (0xb044, "AFIlluminator"),
        (0xb047, "Quality"),
        (0xb048, "FlashLevel"),
        (0xb049, "ReleaseMode"),
        (0xb04a, "SequenceNumber"),
        (0xb04b, "AntiBlur"),
        (0xb04e, "LongExposureNoiseReduction"),
        (0xb04f, "DynamicRangeOptimizer2"),
        (0xb050, "HighISONoiseReduction"),
    ];
    for &(tag, name) in known {
        if let Some(e) = mn.get(&tag) {
            let val = match e.typ {
                2 => ifd_ascii(&mn, data, tag),
                3 | 4 => ifd_u32_vec(&mn, data, tag, le)
                    .iter()
                    .take(4)
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
                10 => ifd_srational(&mn, data, tag, le)
                    .map(|(n, d)| if d != 0 { format!("{:.2}", f64::from(n) / f64::from(d)) } else { "0".into() })
                    .unwrap_or_default(),
                _ => format!("len={}", e.byte_len()),
            };
            if !val.is_empty() {
                tags.push((name.to_string(), val));
            }
        }
    }
    SonyMakerNote { tags }
}

#[inline]
fn r_u16(b: &[u8], off: usize, le: bool) -> u16 {
    if le {
        u16::from_le_bytes([b[off], b[off + 1]])
    } else {
        u16::from_be_bytes([b[off], b[off + 1]])
    }
}

#[inline]
fn r_u32(b: &[u8], off: usize, le: bool) -> u32 {
    if le {
        u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
    } else {
        u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    struct TiffBuilder {
        buf: Vec<u8>,
    }

    impl TiffBuilder {
        fn new() -> Self {
            Self { buf: Vec::new() }
        }
        fn pad_even(&mut self) {
            if !self.buf.len().is_multiple_of(2) {
                self.buf.push(0);
            }
        }
        fn append(&mut self, bytes: &[u8]) -> u32 {
            self.pad_even();
            let off = self.buf.len() as u32;
            self.buf.extend_from_slice(bytes);
            off
        }
        fn write_ifd(&mut self, mut entries: Vec<(u16, u16, u32, u32)>) -> u32 {
            self.pad_even();
            entries.sort_by_key(|e| e.0);
            let off = self.buf.len() as u32;
            self.buf.extend_from_slice(&(entries.len() as u16).to_le_bytes());
            for (tag, typ, cnt, val) in entries {
                self.buf.extend_from_slice(&tag.to_le_bytes());
                self.buf.extend_from_slice(&typ.to_le_bytes());
                self.buf.extend_from_slice(&cnt.to_le_bytes());
                self.buf.extend_from_slice(&val.to_le_bytes());
            }
            self.buf.extend_from_slice(&0u32.to_le_bytes());
            off
        }
        fn i16_bytes(vals: &[i16]) -> Vec<u8> {
            vals.iter().flat_map(|v| v.to_le_bytes()).collect()
        }
        fn u16_bytes(vals: &[u16]) -> Vec<u8> {
            vals.iter().flat_map(|v| v.to_le_bytes()).collect()
        }
        fn u32_bytes(vals: &[u32]) -> Vec<u8> {
            vals.iter().flat_map(|v| v.to_le_bytes()).collect()
        }
        fn i32_bytes(vals: &[i32]) -> Vec<u8> {
            vals.iter().flat_map(|v| v.to_le_bytes()).collect()
        }
    }

    /// Generates a compact, valid little-endian ARW2 file with encrypted SR2DataIFD,
    /// camera color matrix, DRO tone LUT, 6 WB presets, and optical lens correction curves.
    pub(crate) fn build_synthetic_arw2_bytes(width: u16, height: u16, orientation: u16) -> Vec<u8> {
        assert!(width.is_multiple_of(32) && width > 0 && height > 0);
        let mut b = TiffBuilder::new();
        b.buf.extend_from_slice(b"II");
        b.buf.extend_from_slice(&42u16.to_le_bytes());
        b.buf.extend_from_slice(&0u32.to_le_bytes()); // IFD0 offset placeholder

        // Build encrypted SR2DataIFD region with absolute TIFF offsets.
        let sr2_data_start = b.buf.len() as u32;
        let sr2_key = 0x4433_2211u32;
        let cm_vals: [i16; 9] = [1280, -211, -12, 64, 1151, -159, 31, -259, 1284];
        let lut_x: Vec<i32> = (1..=16).map(|i| i * 2048).collect();
        let lut_y: Vec<i32> = (1..=16)
            .map(|i| ((i as f64 / 16.0).powf(0.55) * 262_000.0) as i32)
            .collect();
        let wb_defs: [(u16, [i16; 3]); 6] = [
            (0x7820, [2624, 1024, 1884]), // Daylight
            (0x7821, [2828, 1024, 1724]), // Cloudy
            (0x7825, [3112, 1024, 1548]), // Shade
            (0x7822, [1632, 1024, 3456]), // Tungsten
            (0x7824, [2372, 1024, 2128]), // Fluorescent
            (0x7823, [3092, 1024, 1644]), // Flash
        ];

        // Reserve SR2DataIFD header slot: count(2) + 9 entries * 12 + next(4) = 114 bytes.
        let sr2_entry_count = 9usize;
        let sr2_ifd_len = 2 + sr2_entry_count * 12 + 4;
        b.buf.resize(sr2_data_start as usize + sr2_ifd_len, 0);

        let cm_off = b.append(&TiffBuilder::i16_bytes(&cm_vals));
        let lx_off = b.append(&TiffBuilder::i32_bytes(&lut_x));
        let ly_off = b.append(&TiffBuilder::i32_bytes(&lut_y));
        let mut sr2_entries: Vec<(u16, u16, u32, u32)> = vec![
            (0x7800, 8, 9, cm_off),
            (0x7805, 9, lut_x.len() as u32, lx_off),
            (0x7806, 9, lut_y.len() as u32, ly_off),
        ];
        for (tag, vals) in wb_defs {
            let off = b.append(&TiffBuilder::i16_bytes(&vals));
            sr2_entries.push((tag, 8, 3, off));
        }
        sr2_entries.sort_by_key(|e| e.0);
        // Align SR2DataIFD length to multiple of 4 bytes for sony_decrypt.
        while !(b.buf.len() - sr2_data_start as usize).is_multiple_of(4) {
            b.buf.push(0);
        }
        let sr2_data_len = (b.buf.len() - sr2_data_start as usize) as u32;
        // Write SR2DataIFD table at sr2_data_start.
        let mut p = sr2_data_start as usize;
        b.buf[p..p + 2].copy_from_slice(&(sr2_entries.len() as u16).to_le_bytes());
        p += 2;
        for (tag, typ, cnt, val) in sr2_entries {
            b.buf[p..p + 2].copy_from_slice(&tag.to_le_bytes());
            b.buf[p + 2..p + 4].copy_from_slice(&typ.to_le_bytes());
            b.buf[p + 4..p + 8].copy_from_slice(&cnt.to_le_bytes());
            b.buf[p + 8..p + 12].copy_from_slice(&val.to_le_bytes());
            p += 12;
        }
        b.buf[p..p + 4].copy_from_slice(&0u32.to_le_bytes());
        // Encrypt SR2DataIFD in place (sony_decrypt is an XOR stream cipher, self-inverse).
        let enc = sony_decrypt(
            &b.buf[sr2_data_start as usize..sr2_data_start as usize + sr2_data_len as usize],
            sr2_key,
        );
        b.buf[sr2_data_start as usize..sr2_data_start as usize + sr2_data_len as usize]
            .copy_from_slice(&enc);

        let sr2_sub_off = b.write_ifd(vec![
            (0x7200, 4, 1, sr2_data_start),
            (0x7201, 4, 1, sr2_data_len),
            (0x7221, 7, 4, sr2_key),
        ]);

        // Sony MakerNote with CreativeStyle & DRO.
        let style_off = b.append(b"Standard\0");
        let mn_off = b.write_ifd(vec![
            (0xb020, 2, 9, style_off),
            (0xb025, 4, 1, 3),
        ]);

        // ExifIFD
        let exp_off = b.append(&TiffBuilder::u32_bytes(&[1, 250]));
        let fnum_off = b.append(&TiffBuilder::u32_bytes(&[35, 10]));
        let fl_off = b.append(&TiffBuilder::u32_bytes(&[16, 1]));
        let lens_off = b.append(b"E PZ 16-50mm F3.5-5.6 OSS\0");
        let exif_off = b.write_ifd(vec![
            (0x829a, 5, 1, exp_off),
            (0x829d, 5, 1, fnum_off),
            (0x8827, 3, 1, 800),
            (0x920a, 5, 1, fl_off),
            (0x927c, 7, 64, mn_off),
            (0xa434, 2, 26, lens_off),
        ]);

        // Build ARW2 compressed strip (width * height bytes) with varying RGB gradients.
        let strip_len = usize::from(width) * usize::from(height);
        let mut strip = vec![0u8; strip_len];
        for row in 0..usize::from(height) {
            let mut pos = row * usize::from(width);
            let blocks = usize::from(width) / 16;
            for blk in 0..blocks {
                let base = (220 + ((row * 17 + blk * 91) % 1000)) as u16;
                let span = (200 + ((row * 29 + blk * 53) % 600)) as u16;
                let min_v = base.min(1800);
                let max_v = (min_v + span).min(2047);
                let diff = u32::from(max_v - min_v);
                let mut sh = 0u32;
                while sh < 4 && (0x80u32 << sh) <= diff {
                    sh += 1;
                }
                let mut bits: u128 = 0;
                bits |= u128::from(max_v & 0x7ff);
                bits |= u128::from(min_v & 0x7ff) << 11;
                bits |= 0u128 << 22; // imax = 0
                bits |= 1u128 << 26; // imin = 1
                let mut boff = 30u32;
                for i in 2..16usize {
                    let pct = ((i * 37 + row * 11 + blk * 19) % 100) as u32;
                    let target = min_v + ((pct * u32::from(max_v - min_v)) / 100) as u16;
                    let d = (u32::from(target.saturating_sub(min_v)) >> sh).min(0x7f);
                    bits |= u128::from(d) << boff;
                    boff += 7;
                }
                strip[pos..pos + 16].copy_from_slice(&bits.to_le_bytes());
                pos += 16;
            }
        }
        let strip_off = b.append(&strip);

        // SubIFD with ARW2 params + optical lens curves.
        let tc_off = b.append(&TiffBuilder::u16_bytes(&[8000, 10400, 12900, 14100]));
        let bl_off = b.append(&TiffBuilder::u16_bytes(&[512, 512, 512, 512]));
        let wb_off = b.append(&TiffBuilder::u16_bytes(&[2956, 1024, 1024, 1972]));
        let cfa_val = u32::from_le_bytes([0, 1, 1, 2]);
        let co_off = b.append(&TiffBuilder::u32_bytes(&[0, 0]));
        let cs_off = b.append(&TiffBuilder::u32_bytes(&[u32::from(width), u32::from(height)]));
        let vig_knots: Vec<i16> = vec![11, 0, 64, 256, 640, 1280, 2112, 3456, 5504, 8192, 11392, 15168];
        let ca_knots: Vec<i16> = vec![
            22, 128, 0, 0, 0, 128, 256, 512, 896, 1152, 1536, 1920,
            1280, 1408, 1408, 1408, 1280, 896, 512, 256, 0, -384, -1024,
        ];
        let dist_knots: Vec<i16> = vec![11, 79, -7, -129, -273, -453, -654, -891, -1136, -1402, -1660, -1933];
        let vig_off = b.append(&TiffBuilder::i16_bytes(&vig_knots));
        let ca_off = b.append(&TiffBuilder::i16_bytes(&ca_knots));
        let dist_off = b.append(&TiffBuilder::i16_bytes(&dist_knots));

        let sub_off = b.write_ifd(vec![
            (0x0100, 3, 1, u32::from(width)),
            (0x0101, 3, 1, u32::from(height)),
            (0x0102, 3, 1, 14),
            (0x0103, 3, 1, 32767),
            (0x0111, 4, 1, strip_off),
            (0x0117, 4, 1, strip_len as u32),
            (0x7010, 3, 4, tc_off),
            (0x7032, 8, vig_knots.len() as u32, vig_off),
            (0x7035, 8, ca_knots.len() as u32, ca_off),
            (0x7037, 8, dist_knots.len() as u32, dist_off),
            (0x7310, 3, 4, bl_off),
            (0x7313, 8, 4, wb_off),
            (0x828e, 1, 4, cfa_val),
            (0xc61d, 3, 1, 16383),
            (0xc61f, 4, 2, co_off),
            (0xc620, 4, 2, cs_off),
        ]);

        // IFD0
        let make_off = b.append(b"SONY\0");
        let model_off = b.append(b"ILCE-6400\0");
        let sw_off = b.append(b"ILCE-6400 v2.00\0");
        let artist_off = b.append(b"Test\0");
        let ifd0_off = b.write_ifd(vec![
            (0x010f, 2, 5, make_off),
            (0x0110, 2, 10, model_off),
            (0x0112, 3, 1, u32::from(orientation)),
            (0x0131, 2, 16, sw_off),
            (0x013b, 2, 5, artist_off),
            (0x014a, 4, 1, sub_off),
            (0x8769, 4, 1, exif_off),
            (0xc634, 1, 4, sr2_sub_off),
        ]);
        b.buf[4..8].copy_from_slice(&ifd0_off.to_le_bytes());
        b.buf
    }

    #[test]
    fn parses_synthetic_arw2_and_decrypts_sr2_profiles() {
        let bytes = build_synthetic_arw2_bytes(64, 64, 1);
        let m = ArwMetadata::parse_bytes(&bytes).expect("parse synthetic ARW2");
        assert_eq!(m.make, "SONY");
        assert_eq!(m.model, "ILCE-6400");
        assert_eq!(m.lens_model, "E PZ 16-50mm F3.5-5.6 OSS");
        assert_eq!(m.iso, Some(800));
        assert_eq!(m.exposure_time, "1/250");
        assert_eq!(m.f_number, "f/3.5");
        assert_eq!(m.compression, 32767);
        assert_eq!((m.raw_width, m.raw_height), (64, 64));

        let prof = &m.raw_profile;
        assert_eq!(
            prof.color_matrix,
            Some([1280, -211, -12, 64, 1151, -159, 31, -259, 1284])
        );
        assert_eq!(prof.wb_presets.len(), 6);
        let lut = prof.tone_lut.as_ref().expect("synthetic tone LUT");
        assert_eq!(lut.input.len(), 16);
        assert_eq!(lut.output.len(), 16);
        assert_eq!(prof.lens_profile.vignetting_knots.len(), 11);
        assert_eq!(prof.lens_profile.distortion_knots.len(), 11);
        assert_eq!(prof.lens_profile.ca_red_knots.len(), 11);
        assert_eq!(prof.lens_profile.ca_blue_knots.len(), 11);
        assert_eq!(prof.creative_style.as_deref(), Some("Standard"));
        assert_eq!(prof.dro_mode, Some(3));
    }

    #[test]
    fn orientation_rotation_swaps_dimensions_and_corners() {
        // 2x1 image: left = red, right = blue
        let img = DecodedRgba {
            width: 2,
            height: 1,
            pixels: vec![
                255, 0, 0, 255, // (0,0) red
                0, 0, 255, 255, // (1,0) blue
            ],
        };
        let r1 = apply_exif_orientation(img.clone(), 1);
        assert_eq!((r1.width, r1.height), (2, 1));
        assert_eq!(&r1.pixels[0..4], &[255, 0, 0, 255]);

        // Orientation 6 (90° CW): becomes 1x2, top=red, bottom=blue
        let r6 = apply_exif_orientation(img.clone(), 6);
        assert_eq!((r6.width, r6.height), (1, 2));
        assert_eq!(&r6.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&r6.pixels[4..8], &[0, 0, 255, 255]);

        // Orientation 8 (90° CCW / 270° CW): becomes 1x2, top=blue, bottom=red
        let r8 = apply_exif_orientation(img, 8);
        assert_eq!((r8.width, r8.height), (1, 2));
        assert_eq!(&r8.pixels[0..4], &[0, 0, 255, 255]);
        assert_eq!(&r8.pixels[4..8], &[255, 0, 0, 255]);
    }

    #[test]
    fn histogram_counts_channels_and_max() {
        let rgba = [
            255, 0, 0, 255,
            0, 255, 0, 255,
            0, 0, 255, 255,
            255, 0, 0, 255,
        ];
        let h = RgbHistogram::from_rgba(&rgba);
        assert_eq!(h.r[255], 2);
        assert_eq!(h.r[0], 2);
        assert_eq!(h.g[255], 1);
        assert_eq!(h.b[255], 1);
        assert!(h.max_count >= 2);
    }

    #[test]
    fn parses_real_card_arw_metadata_and_jpegs() {
        let p1 = Path::new(r"D:\DCIM\100MSDCF\ISA07532.ARW");
        if !p1.exists() {
            return;
        }
        let m = ArwMetadata::open(p1).expect("parse ISA07532.ARW");
        assert_eq!(m.make, "SONY");
        assert_eq!(m.model, "ILCE-6400");
        assert_eq!(m.lens_model, "E PZ 16-50mm F3.5-5.6 OSS");
        assert_eq!(m.iso, Some(8000));
        assert_eq!(m.exposure_time, "1/250");
        assert_eq!(m.f_number, "f/3.5");
        assert_eq!(m.artist, "M Isa");
        assert_eq!(m.xmp_rating, Some(0));
        assert_eq!(m.orientation, 1);
        assert_eq!((m.raw_width, m.raw_height), (6048, 4024));
        assert_eq!(m.crop_size, (6000, 4000));
        assert_eq!(m.crop_origin, (12, 12));
        assert_eq!(m.compression, 32767);
        assert_eq!(m.strip_byte_count, 24_337_152);
        assert!(!m.maker_note.tags.is_empty());

        let thumb = m.decode_thumb_rgba(p1).expect("decode IFD1 thumb");
        assert_eq!((thumb.width, thumb.height), (160, 120));
        let preview = m.decode_preview_rgba(p1).expect("decode IFD0 preview");
        assert_eq!((preview.width, preview.height), (1616, 1080));

        // Check portrait ARW (orientation 8) swaps dimensions
        let p2 = Path::new(r"D:\DCIM\100MSDCF\ISA07533.ARW");
        if p2.exists() {
            let m2 = ArwMetadata::open(p2).expect("parse ISA07533.ARW");
            assert_eq!(m2.orientation, 8);
            let thumb2 = m2.decode_thumb_rgba(p2).expect("decode portrait thumb");
            assert_eq!((thumb2.width, thumb2.height), (120, 160));
            let preview2 = m2.decode_preview_rgba(p2).expect("decode portrait preview");
            assert_eq!((preview2.width, preview2.height), (1080, 1616));
        }
    }

    #[test]
    fn decrypts_sr2_profile_and_lens_curves_from_real_arw() {
        let p = Path::new(r"D:\DCIM\100MSDCF\ISA07532.ARW");
        if !p.exists() {
            return;
        }
        let m = ArwMetadata::open(p).expect("parse ISA07532.ARW");
        let prof = &m.raw_profile;
        assert_eq!(
            prof.color_matrix,
            Some([1280, -211, -12, 64, 1151, -159, 31, -259, 1284])
        );
        assert!(
            prof.wb_presets.len() >= 6,
            "expected >= 6 WB presets, got {}",
            prof.wb_presets.len()
        );
        let lut = prof.tone_lut.as_ref().expect("expected 0x7805/0x7806 tone LUT");
        assert!(lut.input.len() >= 80, "expected >= 80 LUT knots, got {}", lut.input.len());
        assert_eq!(lut.input.len(), lut.output.len());
        for w in lut.output.windows(2) {
            assert!(w[1] >= w[0], "tone LUT output must be monotonically non-decreasing");
        }
        assert_eq!(prof.lens_profile.vignetting_knots.len(), 11);
        assert_eq!(prof.lens_profile.distortion_knots.len(), 11);
        assert_eq!(prof.lens_profile.ca_red_knots.len(), 11);
        assert_eq!(prof.lens_profile.ca_blue_knots.len(), 11);
        assert_eq!(prof.creative_style.as_deref(), Some("Standard"));
    }
}
