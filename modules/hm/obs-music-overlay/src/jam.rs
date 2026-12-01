//! The Spotify Jam link: validation, storage, version and QR code.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};
use thiserror::Error;

const ALLOWED_PREFIXES: [&str; 2] = ["https://spotify.link/", "https://open.spotify.com/"];
const MAX_LEN: usize = 512;
const APP_DIR: &str = "obs-music-overlay";
const FILE_NAME: &str = "jam";

/// Failure to validate or store a Jam link.
#[derive(Debug, Error)]
pub enum JamError {
    /// The link does not start with an allowed Spotify prefix.
    #[error("the link must start with https://spotify.link/ or https://open.spotify.com/")]
    BadHost,
    /// The link is longer than 512 bytes.
    #[error("the link is longer than {MAX_LEN} bytes")]
    TooLong,
    /// The link contains whitespace or control characters.
    #[error("the link must not contain whitespace or control characters")]
    BadChars,
    /// Neither `XDG_STATE_HOME` nor `HOME` is usable.
    #[error("neither XDG_STATE_HOME nor HOME is set to an absolute path")]
    NoStateDir,
    /// Reading, writing or removing the stored link failed.
    #[error("{action} {}", path.display())]
    Io {
        /// What was being attempted.
        action: &'static str,
        /// File involved.
        path: PathBuf,
        /// Underlying failure.
        #[source]
        source: io::Error,
    },
}

/// A validated Jam link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JamLink(String);

impl JamLink {
    /// Validate `text` as a Jam link.
    ///
    /// # Errors
    ///
    /// Returns the matching [`JamError`] when the host prefix, length or
    /// characters are not allowed.
    pub fn parse(text: &str) -> Result<JamLink, JamError> {
        if !ALLOWED_PREFIXES.iter().any(|p| text.starts_with(p)) {
            return Err(JamError::BadHost);
        }
        if text.len() > MAX_LEN {
            return Err(JamError::TooLong);
        }
        if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(JamError::BadChars);
        }
        Ok(JamLink(text.to_owned()))
    }

    /// The link text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Stable 16 hex character hash (FNV-1a 64) of the link.
    #[must_use]
    pub fn version(&self) -> String {
        let hash = self.0.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        format!("{hash:016x}")
    }

    /// The link as a QR code in SVG, black on white.
    ///
    /// # Panics
    ///
    /// Never in practice: a link of at most 512 bytes always fits a QR code.
    #[must_use]
    pub fn qr_svg(&self) -> String {
        QrCode::with_error_correction_level(self.0.as_bytes(), EcLevel::M)
            .expect("a link of at most 512 bytes fits a QR code")
            .render::<svg::Color>()
            .min_dimensions(200, 200)
            .quiet_zone(true)
            .dark_color(svg::Color("#000000"))
            .light_color(svg::Color("#ffffff"))
            .build()
    }
}

/// Where the Jam link is stored on disk.
#[derive(Debug, Clone)]
pub struct JamStore {
    path: PathBuf,
}

fn absolute(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|p| p.is_absolute())
}

impl JamStore {
    /// Store the link at `path`.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// `$XDG_STATE_HOME/obs-music-overlay/jam`, else
    /// `$HOME/.local/state/obs-music-overlay/jam`.
    ///
    /// # Errors
    ///
    /// Returns [`JamError::NoStateDir`] when neither variable gives an
    /// absolute path.
    pub fn default_path() -> Result<PathBuf, JamError> {
        Self::path_from(env::var_os("XDG_STATE_HOME"), env::var_os("HOME"))
    }

    fn path_from(xdg: Option<OsString>, home: Option<OsString>) -> Result<PathBuf, JamError> {
        let base = absolute(xdg)
            .or_else(|| absolute(home).map(|h| h.join(".local/state")))
            .ok_or(JamError::NoStateDir)?;
        Ok(base.join(APP_DIR).join(FILE_NAME))
    }

    fn io_error(&self, action: &'static str, source: io::Error) -> JamError {
        JamError::Io {
            action,
            path: self.path.clone(),
            source,
        }
    }

    /// Read the stored link; a missing file is `Ok(None)`.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or holds an invalid
    /// link.
    pub fn load(&self) -> Result<Option<JamLink>, JamError> {
        match fs::read_to_string(&self.path) {
            Ok(text) => JamLink::parse(text.trim_end_matches('\n')).map(Some),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(self.io_error("reading", err)),
        }
    }

    /// Store `link` atomically (temporary file, then rename).
    ///
    /// # Errors
    ///
    /// Returns an error when the directory or file cannot be written.
    pub fn save(&self, link: &JamLink) -> Result<(), JamError> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(|e| self.io_error("creating", e))?;
        }
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, format!("{}\n", link.as_str())).map_err(|e| self.io_error("writing", e))?;
        fs::rename(&tmp, &self.path).map_err(|e| self.io_error("replacing", e))
    }

    /// Remove the stored link; a missing file is fine.
    ///
    /// # Errors
    ///
    /// Returns an error when the file exists but cannot be removed.
    pub fn clear(&self) -> Result<(), JamError> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(self.io_error("removing", err)),
        }
    }

    /// The file the link is stored in.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://spotify.link/abc123";

    fn store() -> (tempfile::TempDir, JamStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = JamStore::new(dir.path().join("state/jam"));
        (dir, store)
    }

    #[test]
    fn parse_accepts() {
        assert!(JamLink::parse(LINK).is_ok());
        assert!(JamLink::parse("https://open.spotify.com/socialsession/x?si=1").is_ok());
    }

    #[test]
    fn parse_rejects() {
        let long = format!("https://spotify.link/{}", "a".repeat(MAX_LEN));
        let exact = format!("https://spotify.link/{}", "a".repeat(MAX_LEN - 21));
        assert!(JamLink::parse(&exact).is_ok());
        assert!(matches!(JamLink::parse(&long), Err(JamError::TooLong)));
        for bad in [
            "https://evil.example/x",
            "http://spotify.link/x",
            "https://spotify.link.evil.example/x",
            "",
        ] {
            assert!(
                matches!(JamLink::parse(bad), Err(JamError::BadHost)),
                "{bad}"
            );
        }
        for bad in [
            "https://spotify.link/a b",
            "https://spotify.link/a\n",
            "https://spotify.link/a\tb",
            "https://spotify.link/a\u{0}",
            "https://spotify.link/a\u{a0}b",
        ] {
            assert!(
                matches!(JamLink::parse(bad), Err(JamError::BadChars)),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn roundtrip_clear_and_missing() {
        let (_dir, store) = store();
        assert!(store.load().unwrap().is_none());
        let link = JamLink::parse(LINK).unwrap();
        store.save(&link).unwrap();
        assert_eq!(store.load().unwrap(), Some(link));
        let other = JamLink::parse("https://spotify.link/other").unwrap();
        store.save(&other).unwrap();
        assert_eq!(store.load().unwrap(), Some(other));
        store.clear().unwrap();
        assert!(store.load().unwrap().is_none());
        store.clear().unwrap();
    }

    #[test]
    fn invalid_stored_file_is_error() {
        let (_dir, store) = store();
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        fs::write(store.path(), "junk").unwrap();
        assert!(store.load().is_err());
    }

    #[test]
    fn version_is_stable_and_changes() {
        let a = JamLink::parse(LINK).unwrap();
        assert_eq!(a.version().len(), 16);
        assert!(a.version().bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(
            a.version(),
            JamLink::parse("https://spotify.link/b").unwrap().version()
        );
    }

    #[test]
    fn version_known_value() {
        // FNV-1a 64 of "https://spotify.link/" computed independently.
        let link = JamLink::parse("https://spotify.link/").unwrap();
        assert_eq!(link.version(), "174a44ca9871d227");
    }

    #[test]
    fn svg_has_shapes() {
        let svg = JamLink::parse(LINK).unwrap().qr_svg();
        assert!(svg.starts_with("<?xml") || svg.starts_with("<svg"));
        assert!(svg.contains("<path") || svg.contains("<rect"));
    }

    #[test]
    fn default_path_rules() {
        let p = |x: Option<&str>, h: Option<&str>| {
            JamStore::path_from(x.map(OsString::from), h.map(OsString::from))
                .ok()
                .map(|p| p.display().to_string())
        };
        assert_eq!(
            p(Some("/s"), Some("/h")).as_deref(),
            Some("/s/obs-music-overlay/jam")
        );
        assert_eq!(
            p(None, Some("/h")).as_deref(),
            Some("/h/.local/state/obs-music-overlay/jam")
        );
        assert_eq!(
            p(Some("rel"), Some("/h")).as_deref(),
            Some("/h/.local/state/obs-music-overlay/jam")
        );
        assert_eq!(p(None, None), None);
        assert_eq!(p(Some(""), Some("")), None);
    }
}
