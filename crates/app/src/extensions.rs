//! EXPERIMENTAL. Extensions are small web pages in `~/.overseer/extensions/<name>/index.html`, shown on the Extensions page.
//! Each runs in a sandboxed frame: it can't read files, use the network or call Overseer's commands.
//! Overseer sends it the session list, and it can ask for a message to be shown (see docs/EXTENSIONS.md).

use overseer_core::paths;
use std::path::{Component, Path};
use tauri::http::{header, Request, Response, StatusCode};

/// What an extension's page may load: its own files and nothing else.
const POLICY: &str = "default-src 'self' 'unsafe-inline' data:; connect-src 'none'; form-action 'none'; base-uri 'none'";

pub fn list() -> Vec<String> {
    let dirs = std::fs::read_dir(paths::extensions_dir()).into_iter().flatten().flatten();
    let mut names: Vec<String> =
        dirs.filter(|d| d.path().join("index.html").is_file()).filter_map(|d| d.file_name().into_string().ok()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// Answers `overseer-ext://localhost/<name>/<file>`.
pub fn serve(enabled: bool, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let found = enabled.then(|| read(&paths::extensions_dir(), request.uri().path())).flatten();
    let (status, kind, body) = match found {
        Some((kind, body)) => (StatusCode::OK, kind, body),
        None => (StatusCode::NOT_FOUND, "text/plain", b"Not found".to_vec()),
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CONTENT_SECURITY_POLICY, POLICY)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "no-store")
        .body(body)
        .unwrap_or_default()
}

fn read(root: &Path, url_path: &str) -> Option<(&'static str, Vec<u8>)> {
    let path = percent_decode(url_path.trim_start_matches('/'))?;
    let path = Path::new(&path);
    // plain names only: no "..", no drive letters, no absolute paths
    if !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    // a link could still point elsewhere
    let (root, file) = (root.canonicalize().ok()?, root.join(path).canonicalize().ok()?);
    if !file.starts_with(&root) {
        return None;
    }
    let kind = match file.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "woff2" => "font/woff2",
        _ => return None,
    };
    Some((kind, std::fs::read(file).ok()?))
}

fn percent_decode(s: &str) -> Option<String> {
    let (mut out, mut bytes) = (vec![], s.bytes());
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_only_files_inside_the_extensions_folder() {
        let root = std::env::temp_dir().join(format!("overseer-ext-{}", std::process::id()));
        std::fs::create_dir_all(root.join("ext/my panel")).unwrap();
        std::fs::write(root.join("ext/my panel/index.html"), "hi").unwrap();
        std::fs::write(root.join("secret.html"), "no").unwrap();
        let ext = root.join("ext");
        assert_eq!(read(&ext, "/my%20panel/index.html").unwrap().1, b"hi");
        for bad in
            ["/../secret.html", "/my%20panel/../../secret.html", "/%2e%2e/secret.html", "/..%5csecret.html", "/C:/Windows/win.ini", "/x%zz"]
        {
            assert!(read(&ext, bad).is_none(), "{bad}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
