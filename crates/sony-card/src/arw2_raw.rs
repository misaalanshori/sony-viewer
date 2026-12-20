use std::path::Path;

use crate::arw::{ArwMetadata, DecodedRgba};
use crate::types::SonyError;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Decodes a Sony ARW2 14-bit compressed RAW file into an oriented sRGB RGBA buffer.
/// Uses half-size RGGB-to-RGB demosaic (3000x2000 for ILCE-6400), optionally downsampled
/// by `downsample` (>= 1) for fast interactive preview.
pub fn decode_arw2_to_rgba(
    path: &Path,
    meta: &ArwMetadata,
    downsample: usize,
) -> Result<DecodedRgba, SonyError> {
    if meta.compression != 32767 {
        return Err(SonyError::Unsupported(format!(
            "unsupported ARW compression code {}",
            meta.compression
        )));
    }
    let w = meta.raw_width as usize;
    let h = meta.raw_height as usize;
    if w == 0 || h == 0 || !w.is_multiple_of(32) {
        return Err(SonyError::InvalidFormat(format!(
            "invalid ARW2 sensor dimensions {w}x{h}"
        )));
    }
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(meta.strip_offset))?;
    let mut strip = vec![0u8; meta.strip_byte_count as usize];
    f.read_exact(&mut strip)?;

    let bayer = decompress_arw2_strip(&strip, w, h, meta.tone_curve)?;

    // Crop origin aligned to even Bayer boundary
    let ox = (meta.crop_origin.0 as usize) & !1;
    let oy = (meta.crop_origin.1 as usize) & !1;
    let cw = (meta.crop_size.0 as usize).min(w.saturating_sub(ox));
    let ch = (meta.crop_size.1 as usize).min(h.saturating_sub(oy));
    let half_w = cw / 2;
    let half_h = ch / 2;
    let ds = downsample.max(1);
    let out_w = (half_w / ds).max(1);
    let out_h = (half_h / ds).max(1);

    let bl_r = f32::from(meta.black_level[0]);
    let bl_g1 = f32::from(meta.black_level[1]);
    let bl_g2 = f32::from(meta.black_level[2]);
    let bl_b = f32::from(meta.black_level[3]);
    let wl = (meta.white_level as f32 - bl_r).max(1.0);

    // White balance multipliers from Sony SubIFD tag 0x7313 (RGGB, scaled by green) with grey-world fallback.
    let (gain_r, gain_g, gain_b) = if meta.wb_rggb_levels[0] > 0
        && meta.wb_rggb_levels[1] > 0
        && meta.wb_rggb_levels[3] > 0
    {
        let g = f32::from(meta.wb_rggb_levels[1]);
        (
            f32::from(meta.wb_rggb_levels[0]) / g,
            1.0f32,
            f32::from(meta.wb_rggb_levels[3]) / g,
        )
    } else {
        auto_wb_gains(&bayer, w, ox, oy, half_w, half_h, bl_r, bl_g1, bl_g2, bl_b)
    };

    // Estimate a gentle exposure scale from median green luminance so images look bright and natural.
    let mut g_samples = Vec::with_capacity(2048);
    let step_y = (half_h / 32).max(1);
    let step_x = (half_w / 32).max(1);
    for hy in (0..half_h).step_by(step_y) {
        for hx in (0..half_w).step_by(step_x) {
            let y0 = oy + hy * 2;
            let x0 = ox + hx * 2;
            let g1 = (f32::from(bayer[y0 * w + x0 + 1]) - bl_g1).max(0.0);
            let g2 = (f32::from(bayer[(y0 + 1) * w + x0]) - bl_g2).max(0.0);
            g_samples.push(((g1 + g2) * 0.5) / wl);
        }
    }
    g_samples.sort_by(|a, b| a.total_cmp(b));
    let median = g_samples
        .get(g_samples.len() / 2)
        .copied()
        .unwrap_or(0.18)
        .max(0.005);
    let exp_gain = (0.18 / median).clamp(1.0, 12.0);

    let mut pixels = vec![0u8; out_w * out_h * 4];
    for dy in 0..out_h {
        let hy = dy * ds;
        let y0 = oy + hy * 2;
        for dx in 0..out_w {
            let hx = dx * ds;
            let x0 = ox + hx * 2;
            let r_raw = (f32::from(bayer[y0 * w + x0]) - bl_r).max(0.0);
            let g1_raw = (f32::from(bayer[y0 * w + x0 + 1]) - bl_g1).max(0.0);
            let g2_raw = (f32::from(bayer[(y0 + 1) * w + x0]) - bl_g2).max(0.0);
            let b_raw = (f32::from(bayer[(y0 + 1) * w + x0 + 1]) - bl_b).max(0.0);

            let r_lin = (r_raw / wl) * gain_r * exp_gain;
            let g_lin = (((g1_raw + g2_raw) * 0.5) / wl) * gain_g * exp_gain;
            let b_lin = (b_raw / wl) * gain_b * exp_gain;

            let idx = (dy * out_w + dx) * 4;
            pixels[idx] = linear_to_srgb_u8(r_lin);
            pixels[idx + 1] = linear_to_srgb_u8(g_lin);
            pixels[idx + 2] = linear_to_srgb_u8(b_lin);
            pixels[idx + 3] = 255;
        }
    }

    let img = DecodedRgba {
        width: out_w as u32,
        height: out_h as u32,
        pixels,
    };
    Ok(crate::arw::apply_exif_orientation(img, meta.orientation))
}

/// Decodes Sony ARW2 strip bytes into linear 14-bit Bayer sensor values.
pub fn decompress_arw2_strip(
    strip: &[u8],
    width: usize,
    height: usize,
    tone_curve_knots: [u16; 4],
) -> Result<Vec<u16>, SonyError> {
    if !width.is_multiple_of(32) {
        return Err(SonyError::InvalidFormat(format!(
            "ARW2 width must be multiple of 32, got {width}"
        )));
    }
    let expected = width * height;
    if strip.len() < expected {
        return Err(SonyError::Truncated {
            offset: 0,
            expected,
            actual: strip.len(),
        });
    }

    // Build 4096-entry piecewise-linear Sony tone curve LUT.
    let mut curve = [0u16; 4096];
    let knots = [
        0usize,
        (tone_curve_knots[0] >> 2) as usize,
        (tone_curve_knots[1] >> 2) as usize,
        (tone_curve_knots[2] >> 2) as usize,
        (tone_curve_knots[3] >> 2) as usize,
        4095usize,
    ];
    for seg in 0..5 {
        let start = knots[seg].min(4095);
        let end = knots[seg + 1].min(4095);
        let step = 1u16 << seg;
        for j in start..end {
            curve[j + 1] = curve[j].saturating_add(step);
        }
    }

    let mut out = vec![0u16; expected];
    let row_bytes = width;
    for row in 0..height {
        let row_src = &strip[row * row_bytes..(row + 1) * row_bytes];
        let row_dst = &mut out[row * width..(row + 1) * width];
        let mut col = 0usize;
        let mut src_pos = 0usize;
        while col < width {
            // Decode 2 consecutive 16-byte blocks: even columns, then odd columns.
            for parity in 0..2usize {
                let block = &row_src[src_pos..src_pos + 16];
                src_pos += 16;
                let bits = u128::from_le_bytes(block.try_into().unwrap());
                let max = (bits & 0x7ff) as u16;
                let min = ((bits >> 11) & 0x7ff) as u16;
                let imax = ((bits >> 22) & 0xf) as usize;
                let imin = ((bits >> 26) & 0xf) as usize;
                let mut sh = 0u32;
                let diff = u32::from(max.saturating_sub(min));
                while sh < 4 && (0x80u32 << sh) <= diff {
                    sh += 1;
                }
                let mut bit_off = 30u32;
                for i in 0..16usize {
                    let v = if i == imax {
                        max
                    } else if i == imin {
                        min
                    } else {
                        let d = ((bits >> bit_off) & 0x7f) as u16;
                        bit_off += 7;
                        min.saturating_add(d << sh).min(2047)
                    };
                    let lut_idx = (usize::from(v) * 2).min(4095);
                    row_dst[col + i * 2 + parity] = curve[lut_idx];
                }
            }
            col += 32;
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn auto_wb_gains(
    bayer: &[u16],
    w: usize,
    ox: usize,
    oy: usize,
    half_w: usize,
    half_h: usize,
    bl_r: f32,
    bl_g1: f32,
    bl_g2: f32,
    bl_b: f32,
) -> (f32, f32, f32) {
    let (mut sr, mut sg, mut sb, mut n) = (0.0f64, 0.0f64, 0.0f64, 0u64);
    let sy = (half_h / 64).max(1);
    let sx = (half_w / 64).max(1);
    for hy in (0..half_h).step_by(sy) {
        for hx in (0..half_w).step_by(sx) {
            let y0 = oy + hy * 2;
            let x0 = ox + hx * 2;
            sr += f64::from((f32::from(bayer[y0 * w + x0]) - bl_r).max(0.0));
            sg += f64::from(
                ((f32::from(bayer[y0 * w + x0 + 1]) - bl_g1).max(0.0)
                    + (f32::from(bayer[(y0 + 1) * w + x0]) - bl_g2).max(0.0))
                    * 0.5,
            );
            sb += f64::from((f32::from(bayer[(y0 + 1) * w + x0 + 1]) - bl_b).max(0.0));
            n += 1;
        }
    }
    if n == 0 || sr <= 1.0 || sb <= 1.0 {
        return (2.0, 1.0, 1.6);
    }
    ((sg / sr) as f32, 1.0, (sg / sb) as f32)
}

#[inline]
fn linear_to_srgb_u8(x: f32) -> u8 {
    // Soft Reinhard-style highlight rolloff + sRGB transfer
    let c = x.max(0.0);
    let tm = (c * (1.0 + c * 0.15)) / (1.0 + c * 0.85);
    let v = tm.clamp(0.0, 1.0);
    let srgb = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (srgb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arw::RgbHistogram;

    #[test]
    fn decodes_real_card_arw2_raw_to_valid_rgb() {
        let p = Path::new(r"D:\DCIM\100MSDCF\ISA07532.ARW");
        if !p.exists() {
            return;
        }
        let meta = ArwMetadata::open(p).expect("parse ISA07532.ARW");
        // downsample=2 over half-size 3000x2000 -> 1500x1000 fast test!
        let img = decode_arw2_to_rgba(p, &meta, 2).expect("decode ARW2 RAW");
        assert_eq!((img.width, img.height), (1500, 1000));
        assert_eq!(img.pixels.len(), 1500 * 1000 * 4);

        let hist = RgbHistogram::from_rgba(&img.pixels);
        assert!(hist.max_count > 0);
        // Must have genuine dynamic range across R/G/B (not solid black or white)
        let r_bins_used = hist.r.iter().filter(|&&c| c > 0).count();
        let g_bins_used = hist.g.iter().filter(|&&c| c > 0).count();
        let b_bins_used = hist.b.iter().filter(|&&c| c > 0).count();
        assert!(
            r_bins_used > 40 && g_bins_used > 40 && b_bins_used > 40,
            "expected rich dynamic range, got bins R={r_bins_used} G={g_bins_used} B={b_bins_used}"
        );

        // Portrait ARW orientation 8 swaps output dimensions
        let p2 = Path::new(r"D:\DCIM\100MSDCF\ISA07533.ARW");
        if p2.exists() {
            let meta2 = ArwMetadata::open(p2).expect("parse ISA07533.ARW");
            let img2 = decode_arw2_to_rgba(p2, &meta2, 4).expect("decode portrait ARW2");
            assert_eq!((img2.width, img2.height), (500, 750));
        }
    }
}
