//! Upload and form validation.
//!
//! Images are accepted by magic bytes only (PNG, JPEG, WebP), never by name or declared
//! type. Logs (`.log`, `.txt`) must be UTF-8 text; replays (`.coh2rep`) are checked by
//! extension and size. Everything else (executables, HTML, SVG, archives) is refused.
//! Stored names are rebuilt from a strict character set with the extension of the
//! detected kind, so a stored name can never carry a path or a misleading extension.

/// Largest image upload, in bytes.
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
/// Largest log, text or replay upload, in bytes.
pub const MAX_DOC_BYTES: usize = 4 * 1024 * 1024;
/// Most attachments in one report.
pub const MAX_FILES: usize = 4;

/// Form choices, as the page offers them.
pub const CATEGORIES: &[&str] = &[
    "Gameplay / Combat",
    "AI Behavior",
    "Visuals / Models / Map",
    "Audio / Voice",
    "UI / Controls",
    "Multiplayer / Lobby",
    "Crash / Freeze",
    "Other",
];
pub const SEVERITIES: &[&str] = &["Annoying", "Major", "Blocker / Crash", "Minor / Polish"];
pub const ARMIES: &[&str] = &["Soviet", "Wehrmacht", "USF", "OKW", "British", "Any / Menu"];

/// What an upload turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Png,
    Jpeg,
    Webp,
    Log,
    Text,
    Replay,
}

impl FileKind {
    pub fn is_image(self) -> bool {
        matches!(self, FileKind::Png | FileKind::Jpeg | FileKind::Webp)
    }

    pub fn content_type(self) -> &'static str {
        match self {
            FileKind::Png => "image/png",
            FileKind::Jpeg => "image/jpeg",
            FileKind::Webp => "image/webp",
            FileKind::Log | FileKind::Text => "text/plain; charset=utf-8",
            FileKind::Replay => "application/octet-stream",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            FileKind::Png => "png",
            FileKind::Jpeg => "jpg",
            FileKind::Webp => "webp",
            FileKind::Log => "log",
            FileKind::Text => "txt",
            FileKind::Replay => "coh2rep",
        }
    }

    pub fn max_bytes(self) -> usize {
        if self.is_image() {
            MAX_IMAGE_BYTES
        } else {
            MAX_DOC_BYTES
        }
    }

    /// The kind a stored file name implies (used when serving).
    pub fn from_stored_name(name: &str) -> Option<FileKind> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ext.as_str() {
            "png" => FileKind::Png,
            "jpg" => FileKind::Jpeg,
            "webp" => FileKind::Webp,
            "log" => FileKind::Log,
            "txt" => FileKind::Text,
            "coh2rep" => FileKind::Replay,
            _ => return None,
        })
    }
}

/// Image kind from magic bytes alone.
pub fn sniff_image(bytes: &[u8]) -> Option<FileKind> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(FileKind::Png)
    } else if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        Some(FileKind::Jpeg)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(FileKind::Webp)
    } else {
        None
    }
}

fn extension_of(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// The upload's kind: images by magic bytes, logs by extension plus a UTF-8 check,
/// replays by extension. Size limits are checked here too.
pub fn classify(filename: &str, bytes: &[u8]) -> Result<FileKind, String> {
    let shown = sanitize_filename(filename);
    if bytes.is_empty() {
        return Err(format!("{shown}: the file is empty"));
    }
    let kind = if let Some(kind) = sniff_image(bytes) {
        kind
    } else {
        match extension_of(filename).as_str() {
            "png" | "jpg" | "jpeg" | "webp" => {
                return Err(format!("{shown}: not a real PNG, JPEG or WebP image"));
            }
            ext @ ("log" | "txt") => {
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| format!("{shown}: logs must be plain UTF-8 text"))?;
                if text.contains('\0') {
                    return Err(format!("{shown}: logs must be plain UTF-8 text"));
                }
                if ext == "log" {
                    FileKind::Log
                } else {
                    FileKind::Text
                }
            }
            "coh2rep" => FileKind::Replay,
            _ => {
                return Err(format!(
                    "{shown}: only PNG/JPEG/WebP screenshots, .log/.txt logs and .coh2rep replays are accepted"
                ));
            }
        }
    };
    if bytes.len() > kind.max_bytes() {
        return Err(format!(
            "{shown}: too large ({} MB max for this kind of file)",
            kind.max_bytes() / (1024 * 1024)
        ));
    }
    Ok(kind)
}

/// Keep `[A-Za-z0-9._-]`, map the rest to `_`, drop leading dots and any `..`.
/// Never empty, at most 80 characters.
pub fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut out: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while out.contains("..") {
        out = out.replace("..", ".");
    }
    let out = out.trim_start_matches('.').to_string();
    let mut out: String = out.chars().take(80).collect();
    if out.is_empty() {
        out.push_str("file");
    }
    out
}

/// The stored name: `<idx>-<stem>.<ext>` with the extension of the detected kind.
pub fn stored_name(idx: usize, original: &str, kind: FileKind) -> String {
    let clean = sanitize_filename(original);
    let stem = match clean.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s.to_string(),
        _ => clean,
    };
    let stem: String = stem.chars().take(60).collect();
    format!("{idx}-{stem}.{}", kind.extension())
}

/// A stored attachment name as `stored_name` builds it: safe to join to a folder.
pub fn is_safe_stored_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Trim, drop control characters (keeping newlines and tabs when `multiline`),
/// and refuse text longer than `max` characters.
pub fn clean_text(field: &str, value: &str, max: usize, multiline: bool) -> Result<String, String> {
    let cleaned: String = value
        .replace("\r\n", "\n")
        .chars()
        .filter(|&c| !c.is_control() || (multiline && (c == '\n' || c == '\t')))
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.chars().count() > max {
        return Err(format!("{field} is too long ({max} characters max)"));
    }
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[test]
    fn images_by_magic_bytes() {
        assert_eq!(classify("shot.png", PNG), Ok(FileKind::Png));
        assert_eq!(classify("clipboard", PNG), Ok(FileKind::Png));
        assert_eq!(
            classify("a.jpg", &[0xFF, 0xD8, 0xFF, 0xE0, 0]),
            Ok(FileKind::Jpeg)
        );
        assert_eq!(
            classify("a.webp", b"RIFF\0\0\0\0WEBPVP8 "),
            Ok(FileKind::Webp)
        );
    }

    #[test]
    fn disguised_and_unknown_files_are_refused() {
        assert!(classify("evil.png", b"<html><script>alert(1)</script>").is_err());
        assert!(classify("evil.svg", b"<svg onload=alert(1)>").is_err());
        assert!(classify("evil.html", b"<html>").is_err());
        assert!(classify("evil.exe", b"MZ\x90\0").is_err());
        assert!(classify("bin.log", b"\xff\xfe\0binary").is_err());
        assert!(classify("empty.log", b"").is_err());
    }

    #[test]
    fn logs_and_replays() {
        assert_eq!(
            classify("warnings.log", b"line 1\nline 2"),
            Ok(FileKind::Log)
        );
        assert_eq!(classify("notes.TXT", b"hello"), Ok(FileKind::Text));
        assert_eq!(
            classify("match.coh2rep", b"\x01\x02binary"),
            Ok(FileKind::Replay)
        );
        let big = vec![b'a'; MAX_DOC_BYTES + 1];
        assert!(classify("huge.log", &big).is_err());
    }

    #[test]
    fn names_are_sanitized() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("..\\..\\boot.ini"), "boot.ini");
        assert_eq!(sanitize_filename("my shot (1).png"), "my_shot__1_.png");
        assert_eq!(sanitize_filename("...."), "file");
        assert_eq!(sanitize_filename("a..b.png"), "a.b.png");
        assert_eq!(
            stored_name(1, "evil.png.html", FileKind::Png),
            "1-evil.png.png"
        );
        assert_eq!(stored_name(2, "image", FileKind::Jpeg), "2-image.jpg");
        assert!(is_safe_stored_name("1-shot.png"));
        assert!(!is_safe_stored_name("../report.json"));
        assert!(!is_safe_stored_name("a/b.png"));
        assert!(!is_safe_stored_name(".hidden"));
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(clean_text("t", "  hi\u{7}\n ", 10, false).unwrap(), "hi");
        assert_eq!(clean_text("t", "a\r\nb\tc", 10, true).unwrap(), "a\nb\tc");
        assert!(clean_text("t", "abcdef", 5, false).is_err());
    }
}
