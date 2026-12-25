//! Optional, page-independent Linux font snapshot. The broker reads public
//! bytes. All font matching and table parsing happen after renderer lockdown.
#[cfg(not(target_os = "linux"))]
pub(super) fn snapshot() -> Vec<Vec<u8>> {
    vec![]
}

#[cfg(target_os = "linux")]
pub(super) fn snapshot() -> Vec<Vec<u8>> {
    linux::load()
}

#[cfg(target_os = "linux")]
mod linux {
    use lode_ipc::{MAX_FONT_FILES, MAX_FONT_SET};
    use std::fs::{self, File, Metadata};
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    const ROOT: &str = "/usr/share/fonts";
    const MAX_ENTRIES: usize = 4096;
    const MAX_DEPTH: usize = 6;

    // Do not follow links or include user fonts, devices, private files or
    // directories where another user can replace an entry during discovery.
    fn public(m: &Metadata) -> bool {
        m.uid() == 0
            && m.mode() & 0o022 == 0
            && ((m.is_dir() && m.mode() & 5 == 5) || (m.is_file() && m.mode() & 4 == 4))
    }

    fn discover(dir: &Path, depth: usize, left: &mut usize, files: &mut Vec<(PathBuf, u64)>) {
        if depth == 0 || *left == 0 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            if *left == 0 {
                break;
            }
            *left -= 1;
            let Ok(entry) = entry else { continue };
            let Ok(m) = entry.metadata() else { continue };
            if !public(&m) {
                continue;
            }
            let path = entry.path();
            if m.is_dir() {
                discover(&path, depth - 1, left, files);
            } else if (12..=MAX_FONT_SET as u64).contains(&m.len())
                && path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| {
                        ["ttf", "otf", "ttc", "otc"]
                            .iter()
                            .any(|e| ext.eq_ignore_ascii_case(e))
                    })
            {
                files.push((path, m.len()));
            }
        }
    }

    /// One of these is enough: each has Chinese, Japanese and Korean, and is large.
    const HAN: &[&str] = &[
        "NotoSansCJK-Regular.ttc",
        "wqy-zenhei.ttc",
        "wqy-microhei.ttc",
        "DroidSansFallbackFull.ttf",
    ];
    /// Scripts with many readers, which the usual families do not have.
    const SCRIPTS: &[&str] = &[
        "Arabic",
        "Armenian",
        "Bengali",
        "Devanagari",
        "Ethiopic",
        "Georgian",
        "Gujarati",
        "Gurmukhi",
        "Hebrew",
        "Kannada",
        "Khmer",
        "Lao",
        "Malayalam",
        "Math",
        "Myanmar",
        "Sinhala",
        "Symbols",
        "Symbols2",
        "Tamil",
        "Telugu",
        "Thai",
    ];

    /// What to take first. Files are named by convention only, and a wrong guess costs a page a
    /// script or a weight, so nothing is parsed here to learn more.
    fn priority(path: &Path) -> u8 {
        let name = path.file_name().and_then(|s| s.to_str());
        let name = name.unwrap_or_default();
        let (stem, _) = name.rsplit_once('.').unwrap_or((name, ""));
        let (family, face) = stem.split_once('-').unwrap_or((stem, "Regular"));
        match family {
            "DejaVuSans" | "DejaVuSerif" | "DejaVuSansMono" | "LiberationSans"
            | "LiberationSerif" | "LiberationMono" => return u8::from(face != "Regular"),
            "NotoColorEmoji" => return 2,
            // Many scripts and symbols in one file each, or Thai.
            "FreeSans" | "FreeSerif" | "Loma" if face == "Regular" => return 3,
            _ if HAN.contains(&name) => return 2,
            _ => {}
        }
        let script = family.strip_prefix("NotoSans");
        if script.is_some_and(|s| SCRIPTS.contains(&s)) && face == "Regular" {
            return 2;
        }
        let other = [
            "Bold",
            "Italic",
            "Oblique",
            "Light",
            "Thin",
            "Medium",
            "Black",
            "Heavy",
            "Condensed",
            "Sample",
            "sample",
        ];
        4 + u8::from(other.iter().any(|o| stem.contains(o)))
    }

    /// `files` in the order to take them. Small ones come first within a priority: more fit.
    fn order(mut files: Vec<(PathBuf, u64)>) -> Vec<PathBuf> {
        files.sort_by_cached_key(|(p, len)| (priority(p), *len, p.clone()));
        let han = |p: &Path| {
            let name = p.file_name().and_then(|s| s.to_str());
            HAN.iter().position(|h| Some(*h) == name)
        };
        let best = files.iter().filter_map(|(p, _)| han(p)).min();
        files.retain(|(p, _)| han(p).is_none() || han(p) == best);
        files.into_iter().map(|(p, _)| p).collect()
    }

    fn read(path: &Path, remaining: &mut usize) -> Option<Vec<u8>> {
        let file = File::open(path).ok()?;
        let m = file.metadata().ok()?;
        if !public(&m) || !m.is_file() || !(12..=*remaining as u64).contains(&m.len()) {
            return None;
        }
        // Charge malformed and truncated inputs as well.
        *remaining -= m.len() as usize;
        let mut bytes = Vec::new();
        file.take(m.len()).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 != m.len()
            || !matches!(
                &bytes[..4],
                b"\x00\x01\x00\x00" | b"OTTO" | b"ttcf" | b"true"
            )
        {
            return None;
        }
        Some(bytes)
    }

    pub(super) fn load() -> Vec<Vec<u8>> {
        let root = Path::new(ROOT);
        if !root
            .ancestors()
            .all(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && public(&m)))
        {
            return vec![];
        }
        let mut files = vec![];
        let mut left = MAX_ENTRIES;
        discover(root, MAX_DEPTH, &mut left, &mut files);
        let mut remaining = MAX_FONT_SET;
        let mut set = vec![];
        for path in order(files) {
            if set.len() == MAX_FONT_FILES || remaining < 12 {
                break;
            }
            if let Some(data) = read(&path, &mut remaining) {
                set.push(data);
            }
        }
        set
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn ordered(files: &[(&str, u64)]) -> Vec<String> {
            let files = files.iter().map(|(name, len)| {
                let path = Path::new("/usr/share/fonts").join(name);
                (path, *len)
            });
            let name = |p: PathBuf| p.file_name().unwrap().to_str().unwrap().to_owned();
            order(files.collect()).into_iter().map(name).collect()
        }
        #[test]
        fn scripts_come_before_the_weights_of_other_families() {
            let files = [
                ("Inter-Bold.otf", 1),
                ("Inter-Regular.otf", 700_000),
                ("Caladea-Regular.ttf", 60_000),
                ("FreeSerif.ttf", 3_686_360),
                ("NotoSansThai-Regular.ttf", 40_000),
                ("wqy-zenhei.ttc", 16_791_251),
                ("NotoColorEmoji.ttf", 10_788_068),
                ("DejaVuSans-Bold.ttf", 700_000),
                ("LiberationSans-Regular.ttf", 400_000),
            ];
            assert_eq!(
                ordered(&files),
                [
                    "LiberationSans-Regular.ttf",
                    "DejaVuSans-Bold.ttf",
                    "NotoSansThai-Regular.ttf",
                    "NotoColorEmoji.ttf",
                    "wqy-zenhei.ttc",
                    "FreeSerif.ttf",
                    "Caladea-Regular.ttf",
                    "Inter-Regular.otf",
                    "Inter-Bold.otf",
                ]
            );
            assert!(files.iter().map(|f| f.1 as usize).sum::<usize>() < MAX_FONT_SET);
            // The renderer keeps what the broker sends.
            assert_eq!(MAX_FONT_SET as u64, lodestone::MAX_FONT_DATA_BYTES);
        }
        #[test]
        fn one_font_with_chinese_japanese_and_korean_is_taken() {
            let files = [
                ("wqy-microhei.ttc", 5_177_387),
                ("NotoSansCJK-Regular.ttc", 19_484_784),
                ("DroidSansFallbackFull.ttf", 4_033_420),
            ];
            assert_eq!(ordered(&files), ["NotoSansCJK-Regular.ttc"]);
            assert_eq!(ordered(&files[2..]), ["DroidSansFallbackFull.ttf"]);
        }
        #[test]
        fn system_snapshot_is_bounded_even_on_a_machine_without_fonts() {
            let set = load();
            assert!(set.len() <= MAX_FONT_FILES);
            assert!(set.iter().map(Vec::len).sum::<usize>() <= MAX_FONT_SET);
            assert!(set.iter().all(|file| file.len() >= 12));
        }
    }
}
