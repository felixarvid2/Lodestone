//! `--cookie-file`: the persistent cookies of a run, kept in a file between runs (opt-in).
//!
//! [`open`] loads the file into the view's jar when the view is created (a missing file is an
//! empty jar) and remembers the jar; [`save`] writes the jar's persistent cookies back when
//! the shell exits. The text is [`lode_net::CookieJar::save`]'s, checked again on load. The
//! file holds login sessions: it is written to a temporary file next to it (readable by the
//! owner only on Unix) and renamed over it, so a crash never leaves half a file.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use lode_net::CookieJar;

/// Largest cookie file that is read: the jar's caps (3000 cookies of at most 4 KiB) fit well
/// within it.
const MAX_FILE_BYTES: u64 = 16 << 20;

static OPEN: Mutex<Option<(CookieJar, PathBuf)>> = Mutex::new(None);

/// Loads the cookies of `path` into `jar` and remembers both for [`save`].
pub(crate) fn open(jar: &CookieJar, path: &Path) -> Result<(), String> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_FILE_BYTES => {
            return Err(format!("{}: cookie file too large", path.display()));
        }
        Ok(_) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            jar.load(&text);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    }
    *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = Some((jar.clone(), path.to_owned()));
    Ok(())
}

/// Writes the persistent cookies of the jar [`open`] remembered back to its file (nothing
/// without `--cookie-file`).
pub(crate) fn save() -> Result<(), String> {
    let Some((jar, path)) = OPEN.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return Ok(());
    };
    write(&path, &jar.save()).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_jar_comes_back_in_the_next_run() {
        let dir = std::env::temp_dir().join(format!("lode-cookie-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cookies.txt");
        let _ = std::fs::remove_file(&path);
        let url = lode_net::Url::parse("https://a.test/").unwrap();

        let jar = CookieJar::new();
        open(&jar, &path).unwrap();
        jar.store_response(&url, &["keep=1; Max-Age=3600", "session=2"]);
        save().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{mode:o}");
        }

        let next = CookieJar::new();
        open(&next, &path).unwrap();
        let names: Vec<String> = next.list().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["keep"]);
        // Nothing is remembered after a save: a second save writes nothing.
        save().unwrap();
        save().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
