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

    fn discover(dir: &Path, depth: usize, left: &mut usize, files: &mut Vec<PathBuf>) {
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
                files.push(path);
            }
        }
    }

    fn priority(path: &Path) -> u8 {
        match path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
        {
            "DejaVuSans.ttf"
            | "DejaVuSerif.ttf"
            | "DejaVuSansMono.ttf"
            | "LiberationSans-Regular.ttf"
            | "LiberationSerif-Regular.ttf"
            | "LiberationMono-Regular.ttf" => 0,
            "NotoColorEmoji.ttf"
            | "NotoSansCJK-Regular.ttc"
            | "NotoSansArabic-Regular.ttf"
            | "NotoSansDevanagari-Regular.ttf"
            | "NotoSansHebrew-Regular.ttf"
            | "NotoSansThai-Regular.ttf"
            | "NotoSansSymbols2-Regular.ttf" => 1,
            name if name.contains("Regular") => 2,
            _ => 3,
        }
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
        files.sort_by_cached_key(|p| (priority(p), p.clone()));
        let mut remaining = MAX_FONT_SET;
        let mut set = vec![];
        for path in files {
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
        #[test]
        fn a_page_can_show_emoji_before_the_weights_of_other_families() {
            let of = |name: &str| priority(&Path::new("/usr/share/fonts").join(name));
            assert_eq!(of("NotoColorEmoji.ttf"), of("NotoSansCJK-Regular.ttc"));
            assert!(of("NotoColorEmoji.ttf") < of("Lato-Regular.ttf"));
            assert!(of("LiberationSans-Regular.ttf") < of("NotoColorEmoji.ttf"));
            // Every one of these fits, with room for the usual families (sizes in Debian 13).
            let sizes = [19_484_784, 10_788_068, 8_000_000];
            assert!(sizes.iter().sum::<usize>() < MAX_FONT_SET);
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
