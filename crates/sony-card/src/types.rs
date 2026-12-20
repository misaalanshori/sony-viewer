use thiserror::Error;

#[derive(Debug, Error)]
pub enum SonyError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid format: {0}")]
    InvalidFormat(String),
    #[error("truncated data: expected {expected} bytes at offset 0x{offset:x}, got {actual}")]
    Truncated {
        offset: usize,
        expected: usize,
        actual: usize,
    },
    #[error("XML parse error: {0}")]
    Xml(String),
    #[error("JPEG decode error: {0}")]
    Jpeg(String),
    #[error("unsupported feature: {0}")]
    Unsupported(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SonyTimestamp {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub tz_offset_min: Option<i16>,
}

impl SonyTimestamp {
    /// Converts seconds since 1972-01-01 00:00:00 (Sony AVF epoch) into calendar components.
    pub fn from_avf_epoch_1972(secs: u32, tz_offset_min: Option<i16>) -> Self {
        Self::from_epoch_1972_i64(i64::from(secs), tz_offset_min)
    }

    /// Converts Sony AVF epoch UTC seconds to local time by applying `tz_offset_min`.
    pub fn from_avf_epoch_1972_utc_as_local(secs: u32, tz_offset_min: i16) -> Self {
        let shifted = i64::from(secs) + i64::from(tz_offset_min) * 60;
        Self::from_epoch_1972_i64(shifted, Some(tz_offset_min))
    }

    fn from_epoch_1972_i64(secs: i64, tz_offset_min: Option<i16>) -> Self {
        // 1970-01-01 -> 1972-01-01 is 730 days (1970 and 1971 are non-leap years).
        let unix_secs = secs + 730 * 86_400;
        let days = unix_secs.div_euclid(86_400);
        let sod = unix_secs.rem_euclid(86_400) as u32;
        let (year, month, day) = civil_from_days(days);
        Self {
            year: year.clamp(0, u16::MAX as i64) as u16,
            month,
            day,
            hour: (sod / 3600) as u8,
            minute: ((sod % 3600) / 60) as u8,
            second: (sod % 60) as u8,
            tz_offset_min,
        }
    }

    /// Parses AVCHD BCD timestamp: `[tz_half_hours, Y_hi, Y_lo, M, D, h, m, s]`.
    pub fn from_bcd_avchd(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 8 {
            return None;
        }
        let tz_half_hours = bytes[0] as i8;
        let tz_offset_min = i16::from(tz_half_hours) * 30;
        let y_hi = bcd_byte(bytes[1])?;
        let y_lo = bcd_byte(bytes[2])?;
        let month = bcd_byte(bytes[3])?;
        let day = bcd_byte(bytes[4])?;
        let hour = bcd_byte(bytes[5])?;
        let minute = bcd_byte(bytes[6])?;
        let second = bcd_byte(bytes[7])?;
        if !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        Some(Self {
            year: u16::from(y_hi) * 100 + u16::from(y_lo),
            month,
            day,
            hour,
            minute,
            second,
            tz_offset_min: Some(tz_offset_min),
        })
    }

    pub fn format_iso(&self) -> String {
        let base = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        );
        match self.tz_offset_min {
            Some(tz) => format!("{base} {}", format_tz_offset(tz)),
            None => base,
        }
    }
}

fn bcd_byte(b: u8) -> Option<u8> {
    let hi = b >> 4;
    let lo = b & 0x0f;
    if hi <= 9 && lo <= 9 {
        Some(hi * 10 + lo)
    } else {
        None
    }
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u8, u8) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u8, d as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Uuid16(pub [u8; 16]);

impl Uuid16 {
    pub fn format_hyphenated(&self) -> String {
        let b = &self.0;
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Jpeg,
    RawArw,
    VideoMp4,
    VideoMts,
    Audio,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OnDiskStatus {
    Present,
    Missing,
    Orphan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexSlice {
    pub path: String,
    pub total_size: u64,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MIB {
        format!("{:.2} KiB", bytes as f64 / KIB)
    } else if (bytes as f64) < GIB {
        format!("{:.2} MiB", bytes as f64 / MIB)
    } else {
        format!("{:.2} GiB", bytes as f64 / GIB)
    }
}

pub fn format_duration_ms(ms: u32) -> String {
    let total_secs = ms / 1000;
    let centis = (ms % 1000) / 10;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}.{centis:02}")
    } else if centis > 0 {
        format!("{mins:02}:{secs:02}.{centis:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

pub fn format_tz_offset(tz_offset_min: i16) -> String {
    let sign = if tz_offset_min < 0 { '-' } else { '+' };
    let abs = tz_offset_min.unsigned_abs();
    format!("{sign}{:02}:{:02}", abs / 60, abs % 60)
}

pub fn format_hex_dump(base_offset: u64, bytes: &[u8]) -> String {
    let mut lines = Vec::new();
    for (row_idx, chunk) in bytes.chunks(16).enumerate() {
        let addr = base_offset + (row_idx as u64) * 16;
        let mut hex = String::with_capacity(47);
        for i in 0..16 {
            if i > 0 {
                hex.push(' ');
            }
            if let Some(&b) = chunk.get(i) {
                hex.push_str(&format!("{b:02x}"));
            } else {
                hex.push_str("  ");
            }
        }
        let ascii: String = chunk
            .iter()
            .map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' })
            .collect();
        lines.push(format!("{addr:08x}: {hex}  {ascii}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avf_epoch_1972_decodes_exact_sony_timestamps() {
        // 0x67637807 = 2026-12-19 01:33:59 UTC (header created timestamp on D:\)
        let utc = SonyTimestamp::from_avf_epoch_1972(0x6763_7807, Some(0));
        assert_eq!(
            (utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second),
            (2026, 12, 19, 1, 33, 59)
        );
        assert_eq!(utc.format_iso(), "2026-12-19 01:33:59 +00:00");

        // Same UTC shifted to +07:00 (+420 min) = 2026-12-19 08:33:59 +07:00
        let local = SonyTimestamp::from_avf_epoch_1972_utc_as_local(0x6763_7807, 420);
        assert_eq!(
            (local.year, local.month, local.day, local.hour, local.minute, local.second),
            (2026, 12, 19, 8, 33, 59)
        );
        assert_eq!(local.format_iso(), "2026-12-19 08:33:59 +07:00");

        // Shadow DB timestamp 0x6677d878 = 2026-06-23 08:10:32 UTC -> 15:10:32 +07:00
        let shadow = SonyTimestamp::from_avf_epoch_1972_utc_as_local(0x6677_d878, 420);
        assert_eq!(shadow.format_iso(), "2026-06-23 15:10:32 +07:00");

        // Epoch origin 0 = 1972-01-01 00:00:00
        let origin = SonyTimestamp::from_avf_epoch_1972(0, None);
        assert_eq!(origin.format_iso(), "1972-01-01 00:00:00");
    }

    #[test]
    fn bcd_avchd_timestamp_parses_timezone_and_datetime() {
        // From D:\PRIVATE\AVCHD\BDMV\MOVIEOBJ.BDM tail: 0e 20 26 12 19 08 34 00
        let bytes = [0x0e, 0x20, 0x26, 0x12, 0x19, 0x08, 0x34, 0x00];
        let ts = SonyTimestamp::from_bcd_avchd(&bytes).expect("valid BCD timestamp");
        assert_eq!(ts.format_iso(), "2026-12-19 08:34:00 +07:00");
        assert_eq!(ts.tz_offset_min, Some(420));

        // Negative timezone (-5h = -10 half-hours as signed byte 0xf6)
        let neg = [0xf6, 0x20, 0x25, 0x01, 0x02, 0x03, 0x04, 0x05];
        let ts_neg = SonyTimestamp::from_bcd_avchd(&neg).expect("valid negative tz");
        assert_eq!(ts_neg.format_iso(), "2025-01-02 03:04:05 -05:00");

        // Too short or invalid BCD returns None
        assert!(SonyTimestamp::from_bcd_avchd(&[0x0e, 0x20]).is_none());
        assert!(SonyTimestamp::from_bcd_avchd(&[0x00, 0x20, 0x26, 0x1a, 0x01, 0x00, 0x00, 0x00]).is_none());
    }

    #[test]
    fn uuid16_formats_hyphenated_lowercase() {
        let u = Uuid16([
            0x04, 0xc6, 0x5d, 0x1e, 0x76, 0x3e, 0x43, 0x64,
            0x80, 0x21, 0x38, 0xd6, 0x0b, 0x35, 0xbb, 0x52,
        ]);
        assert_eq!(u.format_hyphenated(), "04c65d1e-763e-4364-8021-38d60b35bb52");
    }

    #[test]
    fn formatting_helpers_match_expected_contracts() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.50 KiB");
        assert_eq!(format_bytes(33_554_432), "32.00 MiB");
        assert_eq!(format_bytes(218_126_231), "208.02 MiB");

        assert_eq!(format_duration_ms(0), "00:00");
        assert_eq!(format_duration_ms(32_032), "00:32.03");
        assert_eq!(format_duration_ms(3_723_450), "01:02:03.45");

        assert_eq!(format_tz_offset(420), "+07:00");
        assert_eq!(format_tz_offset(-330), "-05:30");
        assert_eq!(format_tz_offset(0), "+00:00");

        let dump = format_hex_dump(0x10, b"SONY\x00\x01");
        assert_eq!(
            dump,
            "00000010: 53 4f 4e 59 00 01                                SONY.."
        );
    }
}
