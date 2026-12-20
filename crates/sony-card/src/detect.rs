use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedCard {
    pub path: PathBuf,
    pub has_avf_info: bool,
    pub has_m4root: bool,
    pub has_avchd: bool,
    pub has_dcim: bool,
    pub dcim_media_count: usize,
    pub summary: String,
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.is_dir())
        .unwrap_or(false)
}

fn is_media_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_uppercase().as_str(),
                "ARW" | "JPG" | "JPEG" | "HIF" | "HEIF" | "MP4" | "MTS" | "M2TS" | "SR2"
            )
        })
}

/// Strictly read-only check for Sony camera memory card directory structures under `root`.
pub fn inspect_card_candidate(root: &Path) -> Option<DetectedCard> {
    if !root.is_dir() {
        return None;
    }

    let has_avf_info = is_real_dir(&root.join("AVF_INFO"));
    let has_m4root = is_real_dir(&root.join("PRIVATE").join("M4ROOT"))
        || is_real_dir(&root.join("M4ROOT"));
    let has_avchd = is_real_dir(&root.join("PRIVATE").join("AVCHD").join("BDMV"))
        || is_real_dir(&root.join("AVCHD").join("BDMV"));

    let dcim_dir = root.join("DCIM");
    let mut has_sony_msdcf = false;
    let mut dcim_media_count = 0usize;
    if is_real_dir(&dcim_dir)
        && let Ok(entries) = std::fs::read_dir(&dcim_dir)
    {
        for entry in entries.flatten() {
            let sub = entry.path();
            if !is_real_dir(&sub) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_uppercase();
            if name.ends_with("MSDCF") {
                has_sony_msdcf = true;
            }
            if let Ok(files) = std::fs::read_dir(&sub) {
                for f in files.flatten() {
                    let ft = f.file_type();
                    if ft.is_ok_and(|t| t.is_file()) && is_media_extension(&f.path()) {
                        dcim_media_count += 1;
                    }
                }
            }
        }
    }

    let has_dcim = is_real_dir(&dcim_dir) && (has_sony_msdcf || has_avf_info || has_m4root || has_avchd);
    if !(has_avf_info || has_m4root || has_avchd || has_sony_msdcf) {
        return None;
    }

    let mut parts = Vec::new();
    if has_avf_info {
        parts.push("AVF_INFO".to_string());
    }
    if has_m4root {
        parts.push("M4ROOT".to_string());
    }
    if has_avchd {
        parts.push("AVCHD".to_string());
    }
    if has_dcim {
        if dcim_media_count > 0 {
            parts.push(format!("{dcim_media_count} DCIM files"));
        } else {
            parts.push("DCIM".to_string());
        }
    }

    Some(DetectedCard {
        path: root.to_path_buf(),
        has_avf_info,
        has_m4root,
        has_avchd,
        has_dcim,
        dcim_media_count,
        summary: parts.join(" · "),
    })
}

/// Filters and sorts candidate roots that look like Sony camera memory cards.
pub fn detect_sony_cards_in(roots: &[PathBuf]) -> Vec<DetectedCard> {
    let mut found: Vec<DetectedCard> = roots
        .iter()
        .filter_map(|p| inspect_card_candidate(p))
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// Scans mounted OS volumes / drive letters for Sony camera memory cards (strictly read-only).
pub fn detect_system_sony_cards() -> Vec<DetectedCard> {
    let mut candidates = Vec::new();

    #[cfg(windows)]
    {
        for letter in b'C'..=b'Z' {
            candidates.push(PathBuf::from(format!("{}:\\", letter as char)));
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(entries) = std::fs::read_dir("/Volumes") {
            for entry in entries.flatten() {
                candidates.push(entry.path());
            }
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for base in ["/media", "/run/media"] {
            if let Ok(users) = std::fs::read_dir(base) {
                for u in users.flatten() {
                    if let Ok(mounts) = std::fs::read_dir(u.path()) {
                        for m in mounts.flatten() {
                            candidates.push(m.path());
                        }
                    }
                }
            }
        }
        if let Ok(mounts) = std::fs::read_dir("/mnt") {
            for m in mounts.flatten() {
                candidates.push(m.path());
            }
        }
    }

    detect_sony_cards_in(&candidates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sony_card_detect_test_{label}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn inspect_card_candidate_identifies_sony_structures_and_ignores_unrelated_dirs() {
        let empty = temp_dir("empty");
        assert!(inspect_card_candidate(&empty).is_none());
        let _ = fs::remove_dir_all(&empty);

        let apple = temp_dir("apple");
        fs::create_dir_all(apple.join("DCIM").join("100APPLE")).unwrap();
        fs::write(apple.join("DCIM").join("100APPLE").join("IMG_0001.JPG"), b"x").unwrap();
        assert!(inspect_card_candidate(&apple).is_none());
        let _ = fs::remove_dir_all(&apple);

        let msdcf = temp_dir("msdcf");
        fs::create_dir_all(msdcf.join("DCIM").join("100MSDCF")).unwrap();
        fs::write(msdcf.join("DCIM").join("100MSDCF").join("DSC00001.ARW"), b"x").unwrap();
        let det_msdcf = inspect_card_candidate(&msdcf).expect("MSDCF card should be detected");
        assert!(det_msdcf.has_dcim);
        assert!(!det_msdcf.has_avf_info);
        assert!(!det_msdcf.has_m4root);
        assert!(!det_msdcf.has_avchd);
        assert_eq!(det_msdcf.dcim_media_count, 1);
        let _ = fs::remove_dir_all(&msdcf);

        let full = temp_dir("full");
        fs::create_dir_all(full.join("AVF_INFO")).unwrap();
        fs::write(full.join("AVF_INFO").join("AVIN0001.INP"), b"x").unwrap();
        fs::create_dir_all(full.join("PRIVATE").join("M4ROOT")).unwrap();
        fs::write(full.join("PRIVATE").join("M4ROOT").join("MEDIAPRO.XML"), b"x").unwrap();
        fs::create_dir_all(full.join("PRIVATE").join("AVCHD").join("BDMV")).unwrap();
        fs::write(
            full.join("PRIVATE").join("AVCHD").join("BDMV").join("INDEX.BDM"),
            b"x",
        )
        .unwrap();
        fs::create_dir_all(full.join("DCIM").join("100MSDCF")).unwrap();
        fs::write(full.join("DCIM").join("100MSDCF").join("ISA00001.ARW"), b"x").unwrap();
        let det_full = inspect_card_candidate(&full).expect("full Sony card should be detected");
        assert!(det_full.has_avf_info);
        assert!(det_full.has_m4root);
        assert!(det_full.has_avchd);
        assert!(det_full.has_dcim);
        assert_eq!(det_full.dcim_media_count, 1);
        assert!(!det_full.summary.is_empty());
        let _ = fs::remove_dir_all(&full);
    }

    #[test]
    fn detect_sony_cards_in_filters_and_sorts_candidates() {
        let b = temp_dir("z_card");
        let a = temp_dir("a_card");
        let invalid = temp_dir("invalid");
        let missing = std::env::temp_dir().join("sony_card_detect_nonexistent_xyz_12345");
        fs::create_dir_all(b.join("AVF_INFO")).unwrap();
        fs::create_dir_all(a.join("PRIVATE").join("M4ROOT")).unwrap();

        let found = detect_sony_cards_in(&[b.clone(), invalid.clone(), missing, a.clone()]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].path, a);
        assert_eq!(found[1].path, b);

        let _ = fs::remove_dir_all(&a);
        let _ = fs::remove_dir_all(&b);
        let _ = fs::remove_dir_all(&invalid);
    }
}
