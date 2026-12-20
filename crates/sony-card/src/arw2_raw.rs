use std::path::Path;

use crate::arw::{ArwMetadata, DecodedRgba, SonyLensProfile, SonyToneCurveLut};
use crate::types::SonyError;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WbPresetChoice {
    AsShot,
    Daylight,
    Cloudy,
    Shade,
    Tungsten,
    Fluorescent,
    Flash,
}

impl WbPresetChoice {
    pub fn label(self) -> &'static str {
        match self {
            WbPresetChoice::AsShot => "As-Shot",
            WbPresetChoice::Daylight => "Daylight",
            WbPresetChoice::Cloudy => "Cloudy",
            WbPresetChoice::Shade => "Shade",
            WbPresetChoice::Tungsten => "Tungsten",
            WbPresetChoice::Fluorescent => "Fluorescent",
            WbPresetChoice::Flash => "Flash",
        }
    }

    pub fn next(self) -> Self {
        match self {
            WbPresetChoice::AsShot => WbPresetChoice::Daylight,
            WbPresetChoice::Daylight => WbPresetChoice::Cloudy,
            WbPresetChoice::Cloudy => WbPresetChoice::Shade,
            WbPresetChoice::Shade => WbPresetChoice::Tungsten,
            WbPresetChoice::Tungsten => WbPresetChoice::Fluorescent,
            WbPresetChoice::Fluorescent => WbPresetChoice::Flash,
            WbPresetChoice::Flash => WbPresetChoice::AsShot,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RawDevelopOptions {
    pub apply_sony_color_profile: bool,
    pub apply_lens_profile: bool,
    pub wb_preset: WbPresetChoice,
}

impl Default for RawDevelopOptions {
    fn default() -> Self {
        Self {
            apply_sony_color_profile: true,
            apply_lens_profile: true,
            wb_preset: WbPresetChoice::AsShot,
        }
    }
}

/// Decodes a Sony ARW2 14-bit compressed RAW file into an oriented sRGB RGBA buffer using
/// default embedded Sony color, lens, and as-shot WB profiles.
pub fn decode_arw2_to_rgba(
    path: &Path,
    meta: &ArwMetadata,
    downsample: usize,
) -> Result<DecodedRgba, SonyError> {
    decode_arw2_with_options(path, meta, downsample, RawDevelopOptions::default())
}

/// Decodes a Sony ARW2 14-bit compressed RAW file with selectable embedded Sony profiles.
pub fn decode_arw2_with_options(
    path: &Path,
    meta: &ArwMetadata,
    downsample: usize,
    opts: RawDevelopOptions,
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

    // Resolve white balance multipliers: selected SR2 preset, As-Shot 0x7313, or grey-world fallback.
    let preset_rggb = match opts.wb_preset {
        WbPresetChoice::AsShot => None,
        other => meta
            .raw_profile
            .wb_presets
            .iter()
            .find(|p| p.name == other.label())
            .map(|p| p.rggb),
    };
    let chosen_wb = preset_rggb.unwrap_or(meta.wb_rggb_levels);
    let (gain_r, gain_g, gain_b) = if chosen_wb[0] > 0 && chosen_wb[1] > 0 && chosen_wb[3] > 0 {
        let g = f32::from(chosen_wb[1]);
        (
            f32::from(chosen_wb[0]) / g,
            1.0f32,
            f32::from(chosen_wb[3]) / g,
        )
    } else {
        auto_wb_gains(&bayer, w, ox, oy, half_w, half_h, bl_r, bl_g1, bl_g2, bl_b)
    };

    // Extract full half-size demosaiced linear RGB grid (3000x2000 for ILCE-6400) before resampling/warping.
    let mut full_rgb = vec![[0.0f32; 3]; half_w * half_h];
    for hy in 0..half_h {
        let y0 = oy + hy * 2;
        for hx in 0..half_w {
            let x0 = ox + hx * 2;
            let r_raw = (f32::from(bayer[y0 * w + x0]) - bl_r).max(0.0);
            let g1_raw = (f32::from(bayer[y0 * w + x0 + 1]) - bl_g1).max(0.0);
            let g2_raw = (f32::from(bayer[(y0 + 1) * w + x0]) - bl_g2).max(0.0);
            let b_raw = (f32::from(bayer[(y0 + 1) * w + x0 + 1]) - bl_b).max(0.0);

            full_rgb[hy * half_w + hx] = [
                r_raw / wl,
                ((g1_raw + g2_raw) * 0.5) / wl,
                b_raw / wl,
            ];
        }
    }

    // Optional embedded optical lens corrections (0x7032 vignetting, 0x7035 CA, 0x7037 distortion).
    let lin_rgb = if opts.apply_lens_profile && !meta.raw_profile.lens_profile.is_empty() {
        warp_lens_profile(&full_rgb, half_w, half_h, out_w, out_h, &meta.raw_profile.lens_profile)
    } else if ds == 1 && out_w == half_w && out_h == half_h {
        full_rgb
    } else {
        downsample_box(&full_rgb, half_w, half_h, out_w, out_h, ds)
    };

    // Estimate exposure gain from median green luminance of the processed linear image.
    let mut g_samples = Vec::with_capacity(1024);
    let sy = (out_h / 32).max(1);
    let sx = (out_w / 32).max(1);
    for y in (0..out_h).step_by(sy) {
        for x in (0..out_w).step_by(sx) {
            g_samples.push(lin_rgb[y * out_w + x][1]);
        }
    }
    g_samples.sort_by(|a, b| a.total_cmp(b));
    let use_sony_lut = opts.apply_sony_color_profile && meta.raw_profile.tone_lut.is_some();
    let median = g_samples
        .get(g_samples.len() / 2)
        .copied()
        .unwrap_or(0.05)
        .max(0.005);
    let exp_gain = if use_sony_lut {
        (0.045 / median).clamp(0.25, 12.0)
    } else {
        (0.18 / median).clamp(1.0, 12.0)
    };

    let matrix = if opts.apply_sony_color_profile {
        meta.raw_profile.color_matrix.map(normalize_color_matrix)
    } else {
        None
    };
    let tone_lut = if opts.apply_sony_color_profile {
        meta.raw_profile.tone_lut.as_ref()
    } else {
        None
    };

    let mut pixels = vec![0u8; out_w * out_h * 4];
    for (i, &[rl, gl, bl]) in lin_rgb.iter().enumerate() {
        let mut r = rl * gain_r * exp_gain;
        let mut g = gl * gain_g * exp_gain;
        let mut b = bl * gain_b * exp_gain;

        if let Some(m) = &matrix {
            let nr = (m[0] * r + m[1] * g + m[2] * b).max(0.0);
            let ng = (m[3] * r + m[4] * g + m[5] * b).max(0.0);
            let nb = (m[6] * r + m[7] * g + m[8] * b).max(0.0);
            r = nr;
            g = ng;
            b = nb;
        }

        let idx = i * 4;
        if let Some(lut) = tone_lut {
            pixels[idx] = eval_sony_tone_lut_u8(lut, r);
            pixels[idx + 1] = eval_sony_tone_lut_u8(lut, g);
            pixels[idx + 2] = eval_sony_tone_lut_u8(lut, b);
        } else {
            pixels[idx] = linear_to_srgb_u8(r);
            pixels[idx + 1] = linear_to_srgb_u8(g);
            pixels[idx + 2] = linear_to_srgb_u8(b);
        }
        pixels[idx + 3] = 255;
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

fn normalize_color_matrix(m: [i16; 9]) -> [f32; 9] {
    let mut out = [0.0f32; 9];
    for row in 0..3 {
        let r0 = f32::from(m[row * 3]);
        let r1 = f32::from(m[row * 3 + 1]);
        let r2 = f32::from(m[row * 3 + 2]);
        let sum = r0 + r1 + r2;
        let denom = if sum.abs() > 100.0 { sum } else { 1024.0 };
        out[row * 3] = r0 / denom;
        out[row * 3 + 1] = r1 / denom;
        out[row * 3 + 2] = r2 / denom;
    }
    out
}

fn eval_radial_knots(knots: &[i16], r: f32) -> f32 {
    if knots.is_empty() {
        return 0.0;
    }
    if knots.len() == 1 {
        return f32::from(knots[0]);
    }
    let pos = r.clamp(0.0, 1.0) * (knots.len() - 1) as f32;
    let i0 = (pos.floor() as usize).min(knots.len() - 1);
    let i1 = (i0 + 1).min(knots.len() - 1);
    let frac = pos - i0 as f32;
    f32::from(knots[i0]) * (1.0 - frac) + f32::from(knots[i1]) * frac
}

fn downsample_box(
    src: &[[f32; 3]],
    src_w: usize,
    src_h: usize,
    out_w: usize,
    out_h: usize,
    ds: usize,
) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; out_w * out_h];
    for y in 0..out_h {
        let sy0 = (y * ds).min(src_h.saturating_sub(1));
        let sy1 = (sy0 + ds).min(src_h);
        for x in 0..out_w {
            let sx0 = (x * ds).min(src_w.saturating_sub(1));
            let sx1 = (sx0 + ds).min(src_w);
            let mut acc = [0.0f32; 3];
            let mut count = 0u32;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let p = src[sy * src_w + sx];
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                    count += 1;
                }
            }
            if count > 0 {
                let inv = 1.0 / count as f32;
                out[y * out_w + x] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
            }
        }
    }
    out
}

fn warp_lens_profile(
    src: &[[f32; 3]],
    src_w: usize,
    src_h: usize,
    out_w: usize,
    out_h: usize,
    lp: &SonyLensProfile,
) -> Vec<[f32; 3]> {
    let dst_cx = out_w as f32 * 0.5;
    let dst_cy = out_h as f32 * 0.5;
    let max_r = dst_cx.hypot(dst_cy).max(1.0);
    let src_cx = src_w as f32 * 0.5;
    let src_cy = src_h as f32 * 0.5;
    let mut corrected = vec![[0.0f32; 3]; out_w * out_h];
    for y in 0..out_h {
        let dy = y as f32 + 0.5 - dst_cy;
        let ndy = dy / dst_cy.max(1.0);
        for x in 0..out_w {
            let dx = x as f32 + 0.5 - dst_cx;
            let ndx = dx / dst_cx.max(1.0);
            let r = dx.hypot(dy) / max_r;
            let dist_s = if !lp.distortion_knots.is_empty() {
                (1.0 + eval_radial_knots(&lp.distortion_knots, r) / 16_384.0).clamp(0.75, 1.25)
            } else {
                1.0
            };
            let ca_r = if !lp.ca_red_knots.is_empty() {
                1.0 + eval_radial_knots(&lp.ca_red_knots, r) / 1_048_576.0
            } else {
                1.0
            };
            let ca_b = if !lp.ca_blue_knots.is_empty() {
                1.0 + eval_radial_knots(&lp.ca_blue_knots, r) / 1_048_576.0
            } else {
                1.0
            };
            let vig_gain = if !lp.vignetting_knots.is_empty() {
                2.0_f32.powf((eval_radial_knots(&lp.vignetting_knots, r) / 8_192.0).clamp(-0.5, 2.0))
            } else {
                1.0
            };

            let sx_g = src_cx + ndx * src_cx * dist_s - 0.5;
            let sy_g = src_cy + ndy * src_cy * dist_s - 0.5;
            let sx_r = src_cx + ndx * src_cx * dist_s * ca_r - 0.5;
            let sy_r = src_cy + ndy * src_cy * dist_s * ca_r - 0.5;
            let sx_b = src_cx + ndx * src_cx * dist_s * ca_b - 0.5;
            let sy_b = src_cy + ndy * src_cy * dist_s * ca_b - 0.5;

            let r_val = sample_catmull_rom_ch(src, src_w, src_h, sx_r, sy_r, 0);
            let g_val = sample_catmull_rom_ch(src, src_w, src_h, sx_g, sy_g, 1);
            let b_val = sample_catmull_rom_ch(src, src_w, src_h, sx_b, sy_b, 2);
            corrected[y * out_w + x] = [r_val * vig_gain, g_val * vig_gain, b_val * vig_gain];
        }
    }
    corrected
}

#[inline]
fn cubic_catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    ((a * t + b) * t + c) * t + p1
}

fn sample_catmull_rom_ch(buf: &[[f32; 3]], w: usize, h: usize, sx: f32, sy: f32, ch: usize) -> f32 {
    let max_x = (w - 1) as isize;
    let max_y = (h - 1) as isize;
    let x = sx.clamp(0.0, max_x as f32);
    let y = sy.clamp(0.0, max_y as f32);
    let x1 = x.floor() as isize;
    let y1 = y.floor() as isize;
    let fx = x - x1 as f32;
    let fy = y - y1 as f32;

    let mut rows = [0.0f32; 4];
    for (ri, dy) in (-1isize..=2).enumerate() {
        let yy = (y1 + dy).clamp(0, max_y) as usize * w;
        let x0 = (x1 - 1).clamp(0, max_x) as usize;
        let xa = x1.clamp(0, max_x) as usize;
        let x2 = (x1 + 1).clamp(0, max_x) as usize;
        let x3 = (x1 + 2).clamp(0, max_x) as usize;
        rows[ri] = cubic_catmull_rom(
            buf[yy + x0][ch],
            buf[yy + xa][ch],
            buf[yy + x2][ch],
            buf[yy + x3][ch],
            fx,
        );
    }
    cubic_catmull_rom(rows[0], rows[1], rows[2], rows[3], fy).max(0.0)
}

fn eval_sony_tone_lut_u8(lut: &SonyToneCurveLut, c: f32) -> u8 {
    let Some(&max_x) = lut.input.last().filter(|&&v| v > 0) else {
        return linear_to_srgb_u8(c);
    };
    let Some(&max_y) = lut.output.last().filter(|&&v| v > 0) else {
        return linear_to_srgb_u8(c);
    };
    let x = c.clamp(0.0, 1.0) * max_x as f32;
    if x <= lut.input[0] as f32 {
        let frac = x / (lut.input[0] as f32).max(1.0);
        let y = (lut.output[0] as f32 * frac) / max_y as f32;
        return (y.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    }
    let idx = lut.input.partition_point(|&v| (v as f32) < x);
    let i1 = idx.min(lut.input.len() - 1);
    let i0 = i1.saturating_sub(1);
    let x0 = lut.input[i0] as f32;
    let x1 = lut.input[i1] as f32;
    let t = if x1 > x0 {
        ((x - x0) / (x1 - x0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let y0 = lut.output[i0] as f32;
    let y1 = lut.output[i1] as f32;
    let y = (y0 * (1.0 - t) + y1 * t) / max_y as f32;
    (y.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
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
    fn decodes_synthetic_arw2_and_applies_color_lens_and_wb_profiles() {
        let tmp = std::env::temp_dir().join(format!(
            "sony_card_synth_arw2_{}.ARW",
            std::process::id()
        ));
        let bytes = crate::arw::tests::build_synthetic_arw2_bytes(64, 64, 1);
        std::fs::write(&tmp, &bytes).expect("write synthetic ARW2");
        let meta = ArwMetadata::open(&tmp).expect("open synthetic ARW2");

        let full = decode_arw2_with_options(&tmp, &meta, 1, RawDevelopOptions::default())
            .expect("decode default");
        let no_color = decode_arw2_with_options(
            &tmp,
            &meta,
            1,
            RawDevelopOptions {
                apply_sony_color_profile: false,
                ..Default::default()
            },
        )
        .expect("decode no color");
        let no_lens = decode_arw2_with_options(
            &tmp,
            &meta,
            1,
            RawDevelopOptions {
                apply_lens_profile: false,
                ..Default::default()
            },
        )
        .expect("decode no lens");
        let tungsten = decode_arw2_with_options(
            &tmp,
            &meta,
            1,
            RawDevelopOptions {
                wb_preset: WbPresetChoice::Tungsten,
                ..Default::default()
            },
        )
        .expect("decode tungsten");

        assert_eq!((full.width, full.height), (32, 32));
        assert_ne!(full.pixels, no_color.pixels);
        assert_ne!(full.pixels, no_lens.pixels);
        assert_ne!(full.pixels, tungsten.pixels);
        let hist = RgbHistogram::from_rgba(&full.pixels);
        assert!(hist.r.iter().filter(|&&c| c > 0).count() > 20);
        assert!(hist.g.iter().filter(|&&c| c > 0).count() > 20);
        assert!(hist.b.iter().filter(|&&c| c > 0).count() > 20);

        let corner_luma = |img: &DecodedRgba| -> f64 {
            let mut sum = 0.0;
            let mut n = 0u64;
            for y in 0..4usize {
                for x in 0..4usize {
                    let i = (y * img.width as usize + x) * 4;
                    sum += 0.299 * f64::from(img.pixels[i])
                        + 0.587 * f64::from(img.pixels[i + 1])
                        + 0.114 * f64::from(img.pixels[i + 2]);
                    n += 1;
                }
            }
            sum / n as f64
        };
        assert!(
            corner_luma(&full) > corner_luma(&no_lens),
            "expected vignetting correction to brighten corner: on={:.2} off={:.2}",
            corner_luma(&full),
            corner_luma(&no_lens)
        );

        // Orientation 8 swaps non-square 96x64 sensor -> half-size 48x32 -> oriented 32x48.
        let p_bytes = crate::arw::tests::build_synthetic_arw2_bytes(96, 64, 8);
        std::fs::write(&tmp, &p_bytes).expect("write portrait ARW2");
        let p_meta = ArwMetadata::open(&tmp).expect("open portrait ARW2");
        let p_img = decode_arw2_to_rgba(&tmp, &p_meta, 1).expect("decode portrait ARW2");
        assert_eq!((p_img.width, p_img.height), (32, 48));

        let _ = std::fs::remove_file(&tmp);
    }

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

    #[test]
    fn raw_develop_options_produce_distinct_valid_renders() {
        let p = Path::new(r"D:\DCIM\100MSDCF\ISA07532.ARW");
        if !p.exists() {
            return;
        }
        let meta = ArwMetadata::open(p).expect("parse ISA07532.ARW");
        let full = decode_arw2_with_options(p, &meta, 4, RawDevelopOptions::default())
            .expect("decode with all profiles");
        let no_color = decode_arw2_with_options(
            p,
            &meta,
            4,
            RawDevelopOptions {
                apply_sony_color_profile: false,
                ..Default::default()
            },
        )
        .expect("decode without color profile");
        let no_lens = decode_arw2_with_options(
            p,
            &meta,
            4,
            RawDevelopOptions {
                apply_lens_profile: false,
                ..Default::default()
            },
        )
        .expect("decode without lens profile");
        let tungsten = decode_arw2_with_options(
            p,
            &meta,
            4,
            RawDevelopOptions {
                wb_preset: WbPresetChoice::Tungsten,
                ..Default::default()
            },
        )
        .expect("decode with tungsten preset");

        assert_ne!(full.pixels, no_color.pixels);
        assert_ne!(full.pixels, no_lens.pixels);
        assert_ne!(full.pixels, tungsten.pixels);

        let corner_luma = |img: &DecodedRgba| -> f64 {
            let mut sum = 0.0;
            let mut count = 0u64;
            for y in 0..20usize {
                for x in 0..20usize {
                    let i = (y * img.width as usize + x) * 4;
                    sum += 0.299 * f64::from(img.pixels[i])
                        + 0.587 * f64::from(img.pixels[i + 1])
                        + 0.114 * f64::from(img.pixels[i + 2]);
                    count += 1;
                }
            }
            sum / count as f64
        };
        assert!(
            corner_luma(&full) > corner_luma(&no_lens),
            "expected vignetting correction to brighten corner: on={:.2} off={:.2}",
            corner_luma(&full),
            corner_luma(&no_lens)
        );
    }

    #[test]
    fn lens_warp_identity_preserves_exact_pixels_without_half_pixel_blur() {
        let (w, h) = (32usize, 32usize);
        let mut src = vec![[0.0f32; 3]; w * h];
        for y in 0..h {
            for x in 0..w {
                let v = if (x + y) % 2 == 0 { 0.85 } else { 0.12 };
                let imp = if x == 16 && y == 16 { 1.0 } else { v };
                src[y * w + x] = [imp, v, 1.0 - v];
            }
        }
        let lp = SonyLensProfile {
            vignetting_knots: vec![0; 11],
            ca_red_knots: vec![0; 11],
            ca_blue_knots: vec![0; 11],
            distortion_knots: vec![0; 11],
        };
        let dst = warp_lens_profile(&src, w, h, w, h, &lp);
        for (i, (a, b)) in src.iter().zip(dst.iter()).enumerate() {
            assert!(
                (a[0] - b[0]).abs() < 1e-4
                    && (a[1] - b[1]).abs() < 1e-4
                    && (a[2] - b[2]).abs() < 1e-4,
                "pixel {i} drifted at identity warp: src={a:?} dst={b:?}"
            );
        }
    }

    #[test]
    fn lens_warp_keeps_uniform_microcontrast_without_blurry_splotches() {
        let (sw, sh, ow, oh) = (600usize, 400usize, 300usize, 200usize);
        let mut seed = 0x1234_5678u64;
        let mut src = vec![[0.0f32; 3]; sw * sh];
        for px in &mut src {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let n = ((seed >> 40) as f32) / (1u64 << 24) as f32;
            *px = [n, n, n];
        }
        let lp = SonyLensProfile {
            vignetting_knots: Vec::new(),
            ca_red_knots: Vec::new(),
            ca_blue_knots: Vec::new(),
            distortion_knots: vec![79, -7, -129, -273, -453, -654, -891, -1136, -1402, -1660, -1933],
        };
        let dst = warp_lens_profile(&src, sw, sh, ow, oh, &lp);
        let mut min_var = f64::INFINITY;
        let mut max_var = 0.0f64;
        for ty in (30..170).step_by(20) {
            for tx in (40..260).step_by(20) {
                let mut sum = 0.0;
                let mut sum_sq = 0.0;
                let mut count = 0.0;
                for y in ty..ty + 20 {
                    for x in tx..tx + 20 {
                        let v = f64::from(dst[y * ow + x][1]);
                        sum += v;
                        sum_sq += v * v;
                        count += 1.0;
                    }
                }
                let mean = sum / count;
                let var = (sum_sq / count - mean * mean).max(0.0);
                min_var = min_var.min(var);
                max_var = max_var.max(var);
            }
        }
        assert!(
            min_var > 0.0 && max_var / min_var < 2.2,
            "expected uniform sharpness across radial warp, got min_var={min_var:.5} max_var={max_var:.5} ratio={:.2}",
            max_var / min_var.max(1e-9)
        );
    }
}
