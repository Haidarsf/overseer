use overseer_core::updates::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::Path;

const DOWNLOADS: &str = "https://github.com/Haidarsf/overseer/releases/download/v9.1.0/";
const SETUP: &str = "Overseer-Setup-9.1.0-x64.exe";

fn release_json() -> Value {
    json!({
        "tag_name": "v9.1.0", "draft": false, "prerelease": false,
        "html_url": "https://github.com/Haidarsf/overseer/releases/tag/v9.1.0",
        "body": "## Added\r\n- **Updates** from `Settings`\r\n\r\n**Full Changelog**: https://example",
        "assets": [
            { "name": "overseer-win-x64.zip", "size": 10, "browser_download_url": format!("{DOWNLOADS}overseer-win-x64.zip") },
            { "name": SETUP, "size": 11, "browser_download_url": format!("{DOWNLOADS}{SETUP}") },
        ],
    })
}

fn release(edit: impl FnOnce(&mut Value)) -> Option<Release> {
    let mut o = release_json();
    edit(&mut o);
    parse(&o.to_string())
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// Serves fixed bodies per address, like GitHub's release downloads.
struct FakeGitHub {
    files: HashMap<String, Vec<u8>>,
    requested: RefCell<Vec<String>>,
}
impl FakeGitHub {
    fn new(files: &[(&str, &[u8])]) -> Self {
        let files = files.iter().map(|(name, body)| (format!("{DOWNLOADS}{name}"), body.to_vec())).collect();
        Self { files, requested: RefCell::default() }
    }
}
impl Web for FakeGitHub {
    fn get(&self, url: &str) -> Result<(u64, Box<dyn Read>), String> {
        self.requested.borrow_mut().push(url.into());
        let body = self.files.get(url).ok_or("not found.")?.clone();
        Ok((body.len() as u64, Box::new(Cursor::new(body))))
    }
}

fn fetch(web: &FakeGitHub, r: &Release, dir: &Path, progress: impl FnMut(f64) -> bool) -> Result<Option<std::path::PathBuf>, String> {
    download(web, r, installer(r, "x86_64").unwrap(), dir, progress)
}

#[test]
fn parses_tags() {
    for (tag, v) in [("v0.3.0", (0, 3, 0)), ("1.2", (1, 2, 0)), ("v1.4.2-beta.1", (1, 4, 2)), ("V2", (2, 0, 0))] {
        assert_eq!(parse_tag(tag), Some(v));
    }
    assert_eq!(parse_tag(""), None);
    assert_eq!(parse_tag("nightly"), None);
}

#[test]
fn reads_releases_but_not_drafts() {
    let r = release(|_| {}).unwrap();
    assert_eq!((r.version, r.assets.len()), ((9, 1, 0), 2));
    assert!(r.version > current() && r.version < (10, 0, 0));
    assert!(release(|o| o["draft"] = true.into()).is_none());
    assert!(release(|o| o["prerelease"] = true.into()).is_none());
    assert_eq!(release(|o| o["html_url"] = "https://evil.example".into()).unwrap().page, RELEASES_PAGE);
}

#[test]
fn picks_the_installer_for_this_machine_from_this_repo_only() {
    let r = release(|_| {}).unwrap();
    assert_eq!(installer(&r, "x86_64").unwrap().name, SETUP);
    assert!(installer(&r, "aarch64").is_none()); // no Arm installer: open the download page instead
    let elsewhere = release(|o| o["assets"][1]["browser_download_url"] = format!("https://evil.example/{SETUP}").into()).unwrap();
    assert!(installer(&elsewhere, "x86_64").is_none());
    assert!(!is_trusted_url("https://github.com/someone/overseer/releases/download/v1/x.exe"));
    assert!(!is_trusted_url("https://github.com/Haidarsf/overseer/releases/download/../../x.exe"));
}

#[test]
fn reads_checksum_files() {
    let h = "a".repeat(64);
    let some = Some(h.clone());
    assert_eq!(hash_from_sums(&format!("{}  {SETUP}\n", h.to_uppercase()), SETUP), some);
    assert_eq!(hash_from_sums(&format!("{h} *{SETUP}"), SETUP), some);
    assert_eq!(hash_from_sums(&h, "anything"), some);
    assert_eq!(hash_from_sums(&format!("{h}  other.exe"), SETUP), None);
    assert_eq!(hash_from_sums("not a hash", "x"), None);
}

#[test]
fn downloads_and_verifies_with_githubs_digest() {
    let (dir, body) = (tempfile::tempdir().unwrap(), b"pretend installer");
    let r = release(|o| o["assets"][1]["digest"] = format!("sha256:{}", sha(body)).into()).unwrap();
    let mut seen = vec![];
    let web = FakeGitHub::new(&[(SETUP, body)]);
    let path = fetch(&web, &r, dir.path(), |p| {
        seen.push(p);
        true
    });
    assert_eq!(std::fs::read(path.unwrap().unwrap()).unwrap(), body);
    assert_eq!(seen.last(), Some(&1.0));
    // cancelling leaves nothing behind
    let other = tempfile::tempdir().unwrap();
    assert_eq!(fetch(&web, &r, other.path(), |_| false), Ok(None));
    assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0);
}

#[test]
fn falls_back_to_the_sha256_file() {
    let (dir, body) = (tempfile::tempdir().unwrap(), b"pretend installer 2");
    let sums_name = format!("{SETUP}.sha256");
    let r = release(|o| {
        let sums = json!({ "name": sums_name, "size": 96, "browser_download_url": format!("{DOWNLOADS}{sums_name}") });
        o["assets"].as_array_mut().unwrap().push(sums);
    });
    let sums = format!("{}  {SETUP}\n", sha(body));
    let web = FakeGitHub::new(&[(SETUP, body), (&sums_name, sums.as_bytes())]);
    assert!(fetch(&web, &r.unwrap(), dir.path(), |_| true).unwrap().unwrap().exists());
}

#[test]
fn refuses_a_tampered_download_and_deletes_it() {
    let dir = tempfile::tempdir().unwrap();
    let r = release(|o| o["assets"][1]["digest"] = format!("sha256:{}", sha(b"the real one")).into()).unwrap();
    let e = fetch(&FakeGitHub::new(&[(SETUP, b"something else")]), &r, dir.path(), |_| true).unwrap_err();
    assert!(e.contains("didn't match"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn refuses_a_download_without_any_checksum() {
    let dir = tempfile::tempdir().unwrap();
    let web = FakeGitHub::new(&[(SETUP, b"x")]);
    assert!(fetch(&web, &release(|_| {}).unwrap(), dir.path(), |_| true).is_err());
    assert!(web.requested.borrow().is_empty()); // never fetched the file itself
}

#[test]
fn runs_the_installer_quietly_and_restarts() {
    let args = installer_args(Path::new(r"C:\Users\x\AppData\Local\Programs\Overseer"));
    for a in ["/SILENT", "/RELAUNCH", "/CLOSEAPPLICATIONS", "/CURRENTUSER"] {
        assert!(args.contains(&a));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        assert!(installer_args(&Path::new(&pf).join("Overseer")).contains(&"/ALLUSERS"));
    }
}

#[test]
fn only_installs_itself_when_the_installer_put_it_there() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!can_install_itself(dir.path()));
    std::fs::write(dir.path().join("unins000.exe"), "").unwrap();
    assert_eq!(can_install_itself(dir.path()), cfg!(windows));
}

#[test]
fn shows_notes_as_plain_text() {
    assert_eq!(plain_notes(&release(|_| {}).unwrap().notes), "Added\n• Updates from Settings");
}
