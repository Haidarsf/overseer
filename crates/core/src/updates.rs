//! Checks GitHub for a newer release and, on Windows copies made with the Overseer installer, downloads the
//! setup program, verifies its SHA-256 and runs it quietly.
//! Only talks to api.github.com and this repository's release downloads, and sends no personal data.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const RELEASES_PAGE: &str = "https://github.com/Haidarsf/overseer/releases";
const LATEST_API: &str = "https://api.github.com/repos/Haidarsf/overseer/releases/latest";
const DOWNLOADS: &str = "https://github.com/Haidarsf/overseer/releases/download/";

pub type Version = (u32, u32, u32);

pub fn current() -> Version {
    parse_tag(crate::VERSION).unwrap_or_default()
}

pub fn version_text(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    pub page: String,
    pub assets: Vec<Asset>,
}

/// "v1.2.3", "1.2", "v1.2.3-beta+5" → 1.2.3 (what follows the numbers is ignored)
pub fn parse_tag(tag: &str) -> Option<Version> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    let t = t.split(['-', '+', ' ']).next()?;
    let parts = t.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>()?;
    let at = |i: usize| parts.get(i).copied().unwrap_or(0);
    (parts.len() <= 4).then(|| (at(0), at(1), at(2)))
}

/// Reads GitHub's answer. None for drafts, pre-releases and tags that aren't versions.
pub fn parse(json: &str) -> Option<Release> {
    let o: Value = serde_json::from_str(json).ok()?;
    if o["draft"] == true || o["prerelease"] == true {
        return None;
    }
    let text = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
    let assets = o["assets"].as_array().into_iter().flatten().filter_map(|a| {
        Some(Asset {
            name: text(a, "name")?,
            url: text(a, "browser_download_url")?,
            size: a["size"].as_u64().unwrap_or(0),
            digest: text(a, "digest"),
        })
    });
    // the page opens in the browser, so only ever this repository's
    let page = text(&o, "html_url").filter(|u| u.starts_with(RELEASES_PAGE)).unwrap_or_else(|| RELEASES_PAGE.into());
    Some(Release {
        version: parse_tag(o["tag_name"].as_str()?)?,
        notes: text(&o, "body").unwrap_or_default(),
        page,
        assets: assets.collect(),
    })
}

// ---------- the network ----------

/// What the updater needs from the web; tests use a made-up one.
pub trait Web {
    fn get(&self, url: &str) -> Result<(u64, Box<dyn Read>), String>;
}

pub struct Http(ureq::Agent);

impl Default for Http {
    fn default() -> Self {
        let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .user_agent(format!("Overseer-updater/{}", crate::VERSION))
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_global(Some(Duration::from_secs(600)))
            .build();
        Self(config.into())
    }
}

impl Web for Http {
    fn get(&self, url: &str) -> Result<(u64, Box<dyn Read>), String> {
        let res = self.0.get(url).header("Accept", "application/vnd.github+json, */*").call().map_err(|e| match e {
            ureq::Error::StatusCode(404) => NOT_FOUND.to_string(),
            ureq::Error::StatusCode(403 | 429) => "GitHub is limiting requests right now. Try again in an hour.".into(),
            ureq::Error::StatusCode(c) => format!("GitHub answered with error {c}."),
            ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => "no internet connection.".into(),
            ureq::Error::Timeout(_) => "GitHub took too long to answer.".into(),
            e => format!("{e}."),
        })?;
        let body = res.into_body();
        Ok((body.content_length().unwrap_or(0), Box::new(body.into_reader())))
    }
}

const NOT_FOUND: &str = "not found.";

fn get_text(web: &dyn Web, url: &str) -> Result<String, String> {
    let mut s = String::new();
    web.get(url)?.1.take(5_000_000).read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

/// The latest published release, or None when there is none yet.
pub fn latest(web: &dyn Web) -> Result<Option<Release>, String> {
    match get_text(web, LATEST_API) {
        Ok(t) => Ok(parse(&t)),
        Err(e) if e == NOT_FOUND => Ok(None),
        Err(e) => Err(e),
    }
}

/// Downloads are only taken from this repository's own release files.
pub fn is_trusted_url(url: &str) -> bool {
    url.starts_with(DOWNLOADS) && !url.contains("..")
}

/// The Windows installer for this kind of processor, if the release has one.
pub fn installer<'a>(r: &'a Release, arch: &str) -> Option<&'a Asset> {
    let suffix = match arch {
        "x86_64" => "-x64.exe",
        "aarch64" => "-arm64.exe",
        _ => return None,
    };
    r.assets.iter().find(|a| {
        let n = a.name.to_lowercase();
        n.starts_with("overseer-setup-") && n.ends_with(suffix) && paths_safe(&a.name) && is_trusted_url(&a.url)
    })
}

fn paths_safe(name: &str) -> bool {
    crate::paths::safe_file_name(name)
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The published SHA-256: GitHub's own digest of the file, or the "<name>.sha256" file next to it.
fn expected_hash(web: &dyn Web, r: &Release, asset: &Asset) -> Result<Option<String>, String> {
    if let Some(h) = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).filter(|h| is_hash(h)) {
        return Ok(Some(h.to_lowercase()));
    }
    let name = format!("{}.sha256", asset.name);
    match r.assets.iter().find(|a| a.name.eq_ignore_ascii_case(&name) && is_trusted_url(&a.url)) {
        Some(sums) => Ok(hash_from_sums(&get_text(web, &sums.url)?, &asset.name)),
        None => Ok(None),
    }
}

/// Reads "<hash>  <file>" lines (sha256sum format), or a file that holds only the hash.
pub fn hash_from_sums(text: &str, file: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let (hash, name) = line.split_once([' ', '\t']).unwrap_or((line, ""));
        let name = name.trim().trim_start_matches('*');
        (is_hash(hash) && (name.is_empty() || name.eq_ignore_ascii_case(file))).then(|| hash.to_lowercase())
    })
}

/// Downloads the installer into `dir` and checks it. `progress` gets 0..1 and returns false to cancel.
/// Ok(None) means cancelled; a file that doesn't match its checksum is deleted.
pub fn download(
    web: &dyn Web,
    r: &Release,
    asset: &Asset,
    dir: &Path,
    mut progress: impl FnMut(f64) -> bool,
) -> Result<Option<PathBuf>, String> {
    if !is_trusted_url(&asset.url) || !paths_safe(&asset.name) {
        return Err("The download isn't from Overseer's GitHub releases.".into());
    }
    let expected = expected_hash(web, r, asset)?
        .ok_or("This release has no checksum for the installer, so it can't be checked. Download it from GitHub instead.")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let target = dir.join(&asset.name);
    let partial = dir.join(format!("{}.part", asset.name));
    let result = (|| {
        let (length, mut body) = web.get(&asset.url)?;
        let total = if length > 0 { length } else { asset.size };
        let mut file = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
        let (mut hash, mut done, mut buffer) = (Sha256::new(), 0u64, vec![0; 128 * 1024]);
        loop {
            let n = body.read(&mut buffer).map_err(|e| format!("the download stopped: {e}."))?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
            hash.update(&buffer[..n]);
            done += n as u64;
            if !progress(if total > 0 { (done as f64 / total as f64).min(1.0) } else { 0.0 }) {
                return Ok(None);
            }
        }
        drop(file);
        let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if actual != expected {
            return Err("The downloaded installer didn't match its checksum, so it was deleted. Try again later.".to_string());
        }
        std::fs::rename(&partial, &target).map_err(|e| e.to_string())?;
        Ok(Some(target))
    })();
    let _ = std::fs::remove_file(&partial);
    result
}

/// The folder Overseer runs from.
pub fn app_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

/// True when this copy came from the Overseer installer, which leaves an uninstaller next to the app.
pub fn can_install_itself(app_dir: &Path) -> bool {
    cfg!(windows) && app_dir.join("unins000.exe").is_file()
}

/// Arguments that make the installer replace this copy without its wizard and start Overseer again.
pub fn installer_args(app_dir: &Path) -> Vec<&'static str> {
    let dir = app_dir.to_string_lossy().to_lowercase();
    let for_everyone = ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .any(|root| !root.is_empty() && dir.starts_with(&format!("{}\\", root.to_lowercase().trim_end_matches('\\'))));
    let who = if for_everyone { "/ALLUSERS" } else { "/CURRENTUSER" };
    vec!["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/RELAUNCH", who]
}

/// Release notes without Markdown marks.
pub fn plain_notes(body: &str) -> String {
    const MAX: usize = 1500;
    let mut lines: Vec<String> = vec![];
    for raw in body.lines().map(str::trim_end).filter(|l| !l.starts_with("**Full Changelog**")) {
        let l = raw.trim_start_matches('#').trim_start();
        let l = l.strip_prefix("- ").or(l.strip_prefix("* ")).map_or(l.to_string(), |r| format!("• {r}"));
        let l = l.replace("**", "").replace('`', "");
        if !l.is_empty() || lines.last().is_some_and(|p| !p.is_empty()) {
            lines.push(l);
        }
    }
    let text = lines.join("\n").trim().to_string();
    match text.char_indices().nth(MAX) {
        Some((cut, _)) => text[..cut].trim_end().to_string() + "…",
        None => text,
    }
}
