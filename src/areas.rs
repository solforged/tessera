//! Cross-platform encrypted private areas (macOS AES-256 APFS sparsebundles and
//! Linux `gocryptfs` vaults) plus `age`-encrypted Git bundle sync/restore over
//! local directories or WebDAV.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use jiff::Timestamp;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::calendar;
use crate::config::{AppConfig, AreaConfig, SecretSource, expand_tilde, home_dir, is_loopback_url};
use crate::error::{Result, TesseraError, validation};
use crate::lock::git_cmd_unsigned;
use crate::wiki_ops::render_indexes;

const IGNORED: &str = "/.fseventsd/\n/.Spotlight-V100/\n/.TemporaryItems/\n/.Trashes/\n.DS_Store\n";
const GITATTRIBUTES: &str = "log.md merge=union\n";
const SYNC_STATE_REL: &str = ".git/memory-wiki-sync.json";
const PROPFIND_BODY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:getetag/><d:getlastmodified/></d:prop></d:propfind>";

static BUNDLE_FILE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^([a-z0-9][a-z0-9._-]*)\.bundle\.age$").expect("valid regex")
});
static DAV_RESPONSE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?is)<(?:[A-Za-z0-9_-]+:)?response\b[^>]*>([\s\S]*?)</(?:[A-Za-z0-9_-]+:)?response>",
    )
    .expect("valid dav regex")
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaState {
    pub name: String,
    pub backend: String,
    pub vault_path: PathBuf,
    pub mountpoint: PathBuf,
    pub exists: bool,
    pub mounted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaSyncReceipt {
    pub area: String,
    pub host: String,
    pub remote: String,
    pub pulled: Vec<String>,
    pub merged: Vec<(String, String)>,
    pub pushed: bool,
    pub head: String,
    pub bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaRestoreReceipt {
    pub area: String,
    pub source: String,
    pub branch: String,
    pub head: String,
}

/// Returns `true` when `<root>/<name>` is a live mountpoint (different `st_dev` than `<root>`).
pub fn is_mounted(root: &Path, name: &str) -> bool {
    let mp = root.join(name);
    let (Ok(rm), Ok(mm)) = (fs::metadata(root), fs::metadata(&mp)) else {
        return false;
    };
    mm.is_dir() && rm.dev() != mm.dev()
}

fn vault_path_for_host(area: &AreaConfig) -> &Path {
    if cfg!(target_os = "macos") {
        &area.image
    } else {
        &area.vault
    }
}

fn backend_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "sparsebundle"
    } else {
        "gocryptfs"
    }
}

pub fn area_status(cfg: &AppConfig) -> Vec<AreaState> {
    cfg.areas
        .values()
        .map(|a| {
            let vp = vault_path_for_host(a).to_path_buf();
            AreaState {
                name: a.name.clone(),
                backend: backend_name().into(),
                exists: vp.exists(),
                mounted: is_mounted(&cfg.wiki_root, &a.name),
                mountpoint: cfg.wiki_root.join(&a.name),
                vault_path: vp,
            }
        })
        .collect()
}

fn need_area<'a>(cfg: &'a AppConfig, name: &str) -> Result<&'a AreaConfig> {
    cfg.areas
        .get(name)
        .ok_or_else(|| validation(format!("unknown area \"{name}\"")))
}

fn run_with_stdin(program: &str, args: &[&str], stdin_bytes: &[u8]) -> Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                validation(format!(
                    "\"{program}\" is not installed on PATH; install it to manage encrypted areas"
                ))
            } else {
                TesseraError::Io(err)
            }
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_bytes);
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        return Err(validation(if stderr.is_empty() {
            if stdout.is_empty() {
                format!("{program} exited with status {}", out.status)
            } else {
                stdout
            }
        } else {
            stderr
        }));
    }
    Ok(out.stdout)
}

fn read_secret_cmd(cmd: &[String], label: &str) -> Result<String> {
    if cmd.is_empty() {
        return Err(validation(format!("no {label} command configured")));
    }
    let arg_refs: Vec<&str> = cmd[1..].iter().map(String::as_str).collect();
    let out = run_with_stdin(&cmd[0], &arg_refs, &[])
        .map_err(|e| validation(format!("the {label} command failed: {e}")))?;
    let secret = String::from_utf8_lossy(&out)
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    if secret.is_empty() {
        return Err(validation(format!("the {label} command printed nothing")));
    }
    Ok(secret)
}

fn attach_vault(root: &Path, area: &AreaConfig, secret: &str) -> Result<()> {
    let mp = root.join(&area.name);
    fs::create_dir_all(&mp)?;
    if fs::read_dir(&mp)?.next().is_some() {
        return Err(validation(format!(
            "{} is not empty: files written there while \"{}\" was locked are unencrypted; move them first",
            mp.display(),
            area.name
        )));
    }
    let mp_str = mp.to_string_lossy().to_string();
    if cfg!(target_os = "macos") {
        let img = area.image.to_string_lossy().to_string();
        run_with_stdin(
            "diskutil",
            &[
                "image",
                "attach",
                "--stdinpass",
                "--nobrowse",
                "--mountPoint",
                &mp_str,
                &img,
            ],
            secret.as_bytes(),
        )?;
    } else {
        let vault = area.vault.to_string_lossy().to_string();
        let mut pw = secret.as_bytes().to_vec();
        pw.push(b'\n');
        run_with_stdin(
            "gocryptfs",
            &["-q", "-passfile", "/dev/stdin", &vault, &mp_str],
            &pw,
        )?;
    }
    if !is_mounted(root, &area.name) {
        return Err(validation(format!(
            "\"{}\" attached but is not mounted at {}",
            area.name,
            mp.display()
        )));
    }
    Ok(())
}

fn create_vault_backing(area: &AreaConfig, secret: &str) -> Result<()> {
    if cfg!(target_os = "macos") {
        if let Some(parent) = area.image.parent() {
            fs::create_dir_all(parent)?;
        }
        let img = area.image.to_string_lossy().to_string();
        let vol = format!("memory-wiki-{}", area.name);
        run_with_stdin(
            "hdiutil",
            &[
                "create",
                "-size",
                &area.size,
                "-type",
                "SPARSEBUNDLE",
                "-fs",
                "APFS",
                "-encryption",
                "AES-256",
                "-stdinpass",
                "-volname",
                &vol,
                &img,
            ],
            secret.as_bytes(),
        )?;
    } else {
        fs::create_dir_all(&area.vault)?;
        let vault = area.vault.to_string_lossy().to_string();
        let mut pw = secret.as_bytes().to_vec();
        pw.push(b'\n');
        run_with_stdin(
            "gocryptfs",
            &["-q", "-init", "-passfile", "/dev/stdin", &vault],
            &pw,
        )?;
    }
    Ok(())
}

pub fn unlock_area(cfg: &AppConfig, name: &str) -> Result<bool> {
    if cfg.default_only {
        return Err(TesseraError::Policy(
            "private areas are disabled in this environment (MEMORY_WIKI_DEFAULT_ONLY)".into(),
        ));
    }
    let area = need_area(cfg, name)?;
    if is_mounted(&cfg.wiki_root, name) {
        return Ok(false);
    }
    let vp = vault_path_for_host(area);
    if !vp.exists() {
        return Err(validation(format!(
            "area \"{name}\" has no vault at {}; run: tessera area create {name} (or area restore {name})",
            vp.display()
        )));
    }
    let pw_cmd = area
        .passphrase
        .as_deref()
        .ok_or_else(|| validation(format!("areas.{name}.passphrase is not configured")))?;
    let secret = read_secret_cmd(pw_cmd, "passphrase")?;
    attach_vault(&cfg.wiki_root, area, &secret)?;
    Ok(true)
}

pub fn lock_area(cfg: &AppConfig, name: &str, force: bool) -> Result<bool> {
    let _area = need_area(cfg, name)?;
    if !is_mounted(&cfg.wiki_root, name) {
        return Ok(false);
    }
    let mp = cfg.wiki_root.join(name);
    let mp_str = mp.to_string_lossy().to_string();
    if cfg!(target_os = "macos") {
        let mut args = vec!["detach", mp_str.as_str()];
        if force {
            args.push("-force");
        }
        run_with_stdin("hdiutil", &args, &[])?;
    } else {
        let mut args = vec!["-u"];
        if force {
            args.push("-z");
        }
        args.push(mp_str.as_str());
        run_with_stdin("fusermount3", &args, &[])?;
    }
    Ok(true)
}

pub fn create_area(cfg: &AppConfig, name: &str) -> Result<()> {
    if cfg.default_only {
        return Err(TesseraError::Policy(
            "private areas are disabled in this environment (MEMORY_WIKI_DEFAULT_ONLY)".into(),
        ));
    }
    let area = need_area(cfg, name)?;
    let vp = vault_path_for_host(area);
    if vp.exists() {
        return Err(validation(format!(
            "area \"{name}\" already has a vault: {}",
            vp.display()
        )));
    }
    let pw_cmd = area
        .passphrase
        .as_deref()
        .ok_or_else(|| validation(format!("areas.{name}.passphrase is not configured")))?;
    let secret = read_secret_cmd(pw_cmd, "passphrase")?;
    create_vault_backing(area, &secret)?;
    attach_vault(&cfg.wiki_root, area, &secret)?;
    let dir = cfg.wiki_root.join(name);
    let init_res = (|| -> Result<()> {
        let date = calendar::local_today();
        fs::write(dir.join(".metadata_never_index"), "")?;
        fs::write(dir.join(".gitignore"), IGNORED)?;
        fs::write(dir.join(".gitattributes"), GITATTRIBUTES)?;
        fs::write(
            dir.join("log.md"),
            format!(
                "# Update Log\n\n## {date}\n\n* **Initialization**: Created the {name} area.\n"
            ),
        )?;
        git_ok(&dir, &["init", "--quiet"])?;
        git_ok(&dir, &["config", "guard.exempt", "true"])?;
        git_ok(&dir, &["add", "--all"])?;
        let out = git_cmd_unsigned(&dir)
            .args([
                "commit",
                "--quiet",
                "-m",
                &format!("Create the {name} area"),
            ])
            .output()?;
        if !out.status.success() {
            return Err(TesseraError::Git(
                String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            ));
        }
        Ok(())
    })();
    let _ = lock_area(cfg, name, true);
    init_res
}

// ---- age-encrypted Git bundle sync & restore ----------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PeerCacheEntry {
    etag: Option<String>,
    #[serde(rename = "lastModified")]
    last_modified: Option<String>,
    sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AreaSyncState {
    host: Option<String>,
    #[serde(rename = "lastPushedHead")]
    last_pushed_head: Option<String>,
    #[serde(rename = "lastPushedAt")]
    last_pushed_at: Option<String>,
    #[serde(default)]
    peers: BTreeMap<String, PeerCacheEntry>,
}

#[derive(Debug, Clone)]
pub struct RemoteBundleEntry {
    pub name: String,
    pub host: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn age_encrypt(plaintext: &[u8], recipients: &[String]) -> Result<Vec<u8>> {
    if recipients.is_empty() {
        return Err(validation(
            "no age_recipient configured; set areas.<name>.age_recipient to an age1... key",
        ));
    }
    let mut args: Vec<&str> = vec!["-e"];
    for r in recipients {
        args.push("-r");
        args.push(r.as_str());
    }
    run_with_stdin("age", &args, plaintext)
}

/// Decrypts ciphertext to `out_file` using `identity_secret` written 0600 inside
/// `work_dir` (which resides inside the mounted encrypted vault), zeroed and unlinked immediately.
pub fn age_decrypt_to_file(
    ciphertext: &[u8],
    identity_secret: &str,
    out_file: &Path,
    work_dir: &Path,
) -> Result<()> {
    let id_file = work_dir.join(format!(
        ".memory-wiki-id-{}-{}",
        std::process::id(),
        ulid::Ulid::generate()
    ));
    let id_bytes = format!("{}\n", identity_secret.trim()).into_bytes();
    fs::write(&id_file, &id_bytes)?;
    let _ = fs::set_permissions(&id_file, fs::Permissions::from_mode(0o600));
    let res = run_with_stdin(
        "age",
        &[
            "-d",
            "-i",
            &id_file.to_string_lossy(),
            "-o",
            &out_file.to_string_lossy(),
        ],
        ciphertext,
    );
    let _ = fs::write(&id_file, vec![0u8; id_bytes.len()]);
    let _ = fs::remove_file(&id_file);
    res.map(|_| ())
}

pub fn parse_webdav_propfind(xml: &str) -> Vec<RemoteBundleEntry> {
    let mut items = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let extract_tag = |block: &str, tag: &str| -> Option<String> {
        let pat = format!(
            r"(?is)<(?:[A-Za-z0-9_-]+:)?{tag}\b[^>]*>([\s\S]*?)</(?:[A-Za-z0-9_-]+:)?{tag}>"
        );
        let re = Regex::new(&pat).ok()?;
        let raw = re.captures(block)?.get(1)?.as_str().trim();
        Some(
            raw.replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&"),
        )
    };
    for caps in DAV_RESPONSE_RE.captures_iter(xml) {
        let block = &caps[1];
        let Some(href) = extract_tag(block, "href") else {
            continue;
        };
        let clean = href.split('?').next().unwrap_or("").trim_end_matches('/');
        let base = clean.rsplit('/').next().unwrap_or("");
        let Some(bm) = BUNDLE_FILE_RE.captures(base) else {
            continue;
        };
        if !seen.insert(base.to_owned()) {
            continue;
        }
        items.push(RemoteBundleEntry {
            name: base.to_owned(),
            host: bm[1].to_ascii_lowercase(),
            etag: extract_tag(block, "getetag").filter(|s| !s.is_empty()),
            last_modified: extract_tag(block, "getlastmodified").filter(|s| !s.is_empty()),
        });
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items
}

enum SyncRemote {
    Local(PathBuf),
    WebDav {
        base_url: String,
        auth_header: Option<String>,
    },
}

impl SyncRemote {
    fn from_area(
        cfg: &AppConfig,
        area: &AreaConfig,
        remote_override: Option<&str>,
    ) -> Result<Self> {
        let spec = remote_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| area.sync.remote.clone())
            .or_else(|| {
                std::env::var("MEMORY_WIKI_SYNC_REMOTE")
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| {
                validation(
                    "no sync remote configured; set sync.remote in .memory-wiki.local.yml (or pass --remote)",
                )
            })?;
        if spec.starts_with("http://") || spec.starts_with("https://") {
            if spec.starts_with("http://") && !is_loopback_url(&spec) {
                return Err(TesseraError::Policy(
                    "WebDAV sync requires https:// (plain http:// is allowed only on loopback)"
                        .into(),
                ));
            }
            let auth_header = build_basic_auth(&area.sync.username, area.sync.password.as_deref())?;
            Ok(Self::WebDav {
                base_url: spec.trim_end_matches('/').to_owned(),
                auth_header,
            })
        } else {
            let expanded = if let Some(rest) = spec.strip_prefix("file://") {
                PathBuf::from(rest)
            } else {
                let p = expand_tilde(&spec, &home_dir());
                if p.is_absolute() {
                    p
                } else {
                    cfg.wiki_root.join(p)
                }
            };
            Ok(Self::Local(expanded))
        }
    }

    fn location(&self) -> String {
        match self {
            Self::Local(p) => p.to_string_lossy().to_string(),
            Self::WebDav { base_url, .. } => base_url.clone(),
        }
    }

    fn list(&self, area: &str) -> Result<Vec<RemoteBundleEntry>> {
        match self {
            Self::Local(base) => {
                let dir = base.join(area);
                let rd = match fs::read_dir(&dir) {
                    Ok(r) => r,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
                    Err(e) => return Err(TesseraError::Io(e)),
                };
                let mut items = Vec::new();
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let Some(host) = BUNDLE_FILE_RE
                        .captures(&name)
                        .map(|bm| bm[1].to_ascii_lowercase())
                    else {
                        continue;
                    };
                    let Ok(meta) = entry.metadata() else { continue };
                    if !meta.is_file() {
                        continue;
                    }
                    let mtime_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    items.push(RemoteBundleEntry {
                        name,
                        host,
                        etag: Some(format!("{}:{mtime_ms}", meta.len())),
                        last_modified: None,
                    });
                }
                items.sort_by(|a, b| a.name.cmp(&b.name));
                Ok(items)
            }
            Self::WebDav {
                base_url,
                auth_header,
            } => {
                let url = format!("{base_url}/{area}/");
                let (code, body) = curl_request(
                    "PROPFIND",
                    &url,
                    auth_header.as_deref(),
                    &[
                        ("Depth", "1"),
                        ("Content-Type", "application/xml; charset=utf-8"),
                    ],
                    Some(PROPFIND_BODY.as_bytes()),
                )?;
                if code == 404 {
                    return Ok(Vec::new());
                }
                if code != 207 && !(200..300).contains(&code) {
                    return Err(validation(format!("WebDAV PROPFIND {url} failed ({code})")));
                }
                Ok(parse_webdav_propfind(&String::from_utf8_lossy(&body)))
            }
        }
    }

    fn get(&self, area: &str, name: &str) -> Result<Vec<u8>> {
        match self {
            Self::Local(base) => Ok(fs::read(base.join(area).join(name))?),
            Self::WebDav {
                base_url,
                auth_header,
            } => {
                let url = format!("{base_url}/{area}/{name}");
                let (code, body) = curl_request("GET", &url, auth_header.as_deref(), &[], None)?;
                if !(200..300).contains(&code) {
                    return Err(validation(format!("WebDAV GET {url} failed ({code})")));
                }
                Ok(body)
            }
        }
    }

    fn put(&self, area: &str, name: &str, data: &[u8]) -> Result<()> {
        match self {
            Self::Local(base) => {
                let dir = base.join(area);
                fs::create_dir_all(&dir)?;
                let tmp = dir.join(format!("{name}.tmp.{}", std::process::id()));
                fs::write(&tmp, data)?;
                let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
                fs::rename(&tmp, dir.join(name))?;
                Ok(())
            }
            Self::WebDav {
                base_url,
                auth_header,
            } => {
                let dir_url = format!("{base_url}/{area}/");
                let _ = curl_request("MKCOL", &dir_url, auth_header.as_deref(), &[], None);
                let dst_url = format!("{base_url}/{area}/{name}");
                let (code, _) = curl_request(
                    "PUT",
                    &dst_url,
                    auth_header.as_deref(),
                    &[("Content-Type", "application/octet-stream")],
                    Some(data),
                )?;
                if !(200..300).contains(&code) {
                    return Err(validation(format!("WebDAV PUT {dst_url} failed ({code})")));
                }
                Ok(())
            }
        }
    }
}

fn build_basic_auth(
    username: &SecretSource,
    password: Option<&[String]>,
) -> Result<Option<String>> {
    if matches!(username, SecretSource::None) && password.is_none() {
        return Ok(None);
    }
    let user = match username {
        SecretSource::None => String::new(),
        SecretSource::Literal(s) => s.clone(),
        SecretSource::Command(cmd) => read_secret_cmd(cmd, "sync username")?,
    };
    let pass = match password {
        Some(cmd) => read_secret_cmd(cmd, "sync password")?,
        None => String::new(),
    };
    let encoded = base64_encode(format!("{user}:{pass}").as_bytes());
    Ok(Some(format!("Basic {encoded}")))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Runs a WebDAV HTTP request via `curl`, passing credentials over `-K -` stdin so
/// tokens never appear in argv.
fn curl_request(
    method: &str,
    url: &str,
    auth: Option<&str>,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<(u16, Vec<u8>)> {
    let tmp_body = if let Some(data) = body {
        let p = std::env::temp_dir().join(format!(
            "tessera-dav-{}-{}.bin",
            std::process::id(),
            ulid::Ulid::generate()
        ));
        fs::write(&p, data)?;
        let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o600));
        Some(p)
    } else {
        None
    };

    let mut cfg_text = format!(
        "silent\nshow-error\nrequest = \"{method}\"\nurl = \"{url}\"\nwrite-out = \"\\n%{{http_code}}\"\n"
    );
    if let Some(a) = auth {
        cfg_text.push_str(&format!("header = \"Authorization: {a}\"\n"));
    }
    for (k, v) in headers {
        cfg_text.push_str(&format!("header = \"{k}: {v}\"\n"));
    }
    if let Some(p) = &tmp_body {
        cfg_text.push_str(&format!("data-binary = \"@{}\"\n", p.to_string_lossy()));
    }

    let out = run_with_stdin("curl", &["-K", "-"], cfg_text.as_bytes());
    if let Some(p) = tmp_body {
        let _ = fs::remove_file(p);
    }
    let raw = out?;
    let split_pos = raw.iter().rposition(|&b| b == b'\n').unwrap_or(0);
    let code_str = String::from_utf8_lossy(&raw[split_pos..]).trim().to_owned();
    let code = code_str.parse::<u16>().unwrap_or(0);
    Ok((code, raw[..split_pos].to_vec()))
}

fn git_ok(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        return Err(TesseraError::Git(if stderr.is_empty() {
            stdout
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn load_area_sync_state(dir: &Path) -> AreaSyncState {
    fs::read_to_string(dir.join(SYNC_STATE_REL))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_area_sync_state(dir: &Path, state: &AreaSyncState) -> Result<()> {
    let path = dir.join(SYNC_STATE_REL);
    fs::write(&path, format!("{}\n", serde_json::to_string_pretty(state)?))?;
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    Ok(())
}

fn pick_branch(branches: &[String]) -> Option<String> {
    if branches.iter().any(|b| b == "main") {
        Some("main".into())
    } else if branches.iter().any(|b| b == "master") {
        Some("master".into())
    } else {
        branches.first().cloned()
    }
}

pub fn sync_area(
    cfg: &AppConfig,
    name: &str,
    remote_override: Option<&str>,
    force_push: bool,
    pull_only: bool,
    push_only: bool,
    allow_dirty: bool,
) -> Result<AreaSyncReceipt> {
    if cfg.default_only {
        return Err(TesseraError::Policy(
            "private areas are disabled in this environment (MEMORY_WIKI_DEFAULT_ONLY)".into(),
        ));
    }
    let area = need_area(cfg, name)?;
    let dir = cfg.wiki_root.join(name);
    let vp = vault_path_for_host(area);
    if (vp.exists() && !is_mounted(&cfg.wiki_root, name))
        || (!is_mounted(&cfg.wiki_root, name) && !dir.join(".git").exists())
    {
        return Err(validation(format!(
            "area \"{name}\" is locked; unlock it with: tessera area unlock {name}"
        )));
    }

    let local_host = area
        .sync
        .host
        .clone()
        .unwrap_or_else(|| cfg.host.clone())
        .to_ascii_lowercase();
    let remote = SyncRemote::from_area(cfg, area, remote_override)?;

    let dirty = git_ok(&dir, &["status", "--porcelain"])?;
    if !dirty.trim().is_empty() && !allow_dirty {
        return Err(validation(format!(
            "area \"{name}\" has uncommitted changes; commit them before syncing"
        )));
    }

    let mut state = load_area_sync_state(&dir);
    state.host = Some(local_host.clone());
    let self_name = format!("{local_host}.bundle.age");

    let mut identity_cache: Option<String> = None;
    let mut need_identity = || -> Result<String> {
        if let Some(id) = &identity_cache {
            return Ok(id.clone());
        }
        let cmd = area.age_identity.as_deref().ok_or_else(|| {
            validation(format!(
                "areas.{name}.age_identity is required to decrypt peer bundles"
            ))
        })?;
        let s = read_secret_cmd(cmd, "age identity")?;
        identity_cache = Some(s.clone());
        Ok(s)
    };

    let entries = remote.list(name)?;
    let remote_has_self = entries.iter().any(|e| e.name == self_name);
    let mut pulled = Vec::new();
    let mut merged = Vec::new();

    if !push_only {
        for entry in &entries {
            let is_self = entry.name == self_name;
            if is_self && state.last_pushed_head.is_some() {
                continue;
            }
            if let Some(cached) = state.peers.get(&entry.host)
                && entry.etag.is_some()
                && cached.etag == entry.etag
            {
                continue;
            }
            let ciphertext = remote.get(name, &entry.name)?;
            let digest = sha256_hex(&ciphertext);
            if let Some(cached) = state.peers.get(&entry.host)
                && cached.sha256 == digest
            {
                state.peers.insert(
                    entry.host.clone(),
                    PeerCacheEntry {
                        etag: entry.etag.clone(),
                        last_modified: entry.last_modified.clone(),
                        sha256: digest,
                    },
                );
                continue;
            }

            let secret = need_identity()?;
            let tmp_bundle = dir.join(".git").join(format!(
                "memory-wiki-import-{}-{}.bundle",
                entry.host,
                std::process::id()
            ));
            let res = (|| -> Result<()> {
                age_decrypt_to_file(&ciphertext, &secret, &tmp_bundle, &dir.join(".git"))?;
                let peer_prefix = format!("refs/remotes/sync-{}", entry.host);
                let refspec = format!("+refs/heads/*:{peer_prefix}/*");
                git_ok(
                    &dir,
                    &["fetch", "--quiet", &tmp_bundle.to_string_lossy(), &refspec],
                )?;
                let refs_out = git_ok(
                    &dir,
                    &["for-each-ref", "--format=%(refname:short)", &peer_prefix],
                )?;
                let branches: Vec<String> = refs_out
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix(&format!("sync-{}/", entry.host)))
                    .map(str::to_owned)
                    .collect();
                if let Some(branch) = pick_branch(&branches) {
                    let peer_ref = format!("{peer_prefix}/{branch}");
                    pulled.push(entry.host.clone());
                    let already = Command::new("git")
                        .args(["-C"])
                        .arg(&dir)
                        .args(["merge-base", "--is-ancestor", &peer_ref, "HEAD"])
                        .status()?
                        .success();
                    if !already {
                        let ff = Command::new("git")
                            .args(["-C"])
                            .arg(&dir)
                            .args(["merge", "--quiet", "--ff-only", &peer_ref])
                            .status()?
                            .success();
                        if ff {
                            merged.push((entry.host.clone(), "fast-forward".into()));
                        } else {
                            let m = git_cmd_unsigned(&dir)
                                .args([
                                    "merge",
                                    "--quiet",
                                    "--no-edit",
                                    "-m",
                                    &format!("Sync {name} from {}", entry.host),
                                    &peer_ref,
                                ])
                                .output()?;
                            if m.status.success() {
                                merged.push((entry.host.clone(), "merge".into()));
                            } else {
                                let unmerged =
                                    git_ok(&dir, &["diff", "--name-only", "--diff-filter=U"])?;
                                let files: Vec<&str> =
                                    unmerged.lines().filter(|l| !l.is_empty()).collect();
                                if !files.is_empty()
                                    && files
                                        .iter()
                                        .all(|f| *f == "index.md" || f.ends_with("/index.md"))
                                {
                                    for (abs, text) in render_indexes(
                                        cfg,
                                        name,
                                        Timestamp::now().as_millisecond(),
                                    )? {
                                        if let Some(parent) = abs.parent() {
                                            fs::create_dir_all(parent)?;
                                        }
                                        fs::write(&abs, text)?;
                                    }
                                    let mut add_args = vec!["add", "--"];
                                    add_args.extend(files.iter().copied());
                                    git_ok(&dir, &add_args)?;
                                    let cm = git_cmd_unsigned(&dir)
                                        .args(["commit", "--quiet", "--no-edit"])
                                        .output()?;
                                    if !cm.status.success() {
                                        return Err(TesseraError::Git(
                                            String::from_utf8_lossy(&cm.stderr).trim().to_owned(),
                                        ));
                                    }
                                    merged.push((entry.host.clone(), "merge-reindexed".into()));
                                } else {
                                    let _ = git_ok(&dir, &["merge", "--abort"]);
                                    return Err(validation(format!(
                                        "merge conflicts in \"{name}\" ({}); resolve manually in {}",
                                        files.join(", "),
                                        dir.display()
                                    )));
                                }
                            }
                        }
                    }
                }
                Ok(())
            })();
            let _ = fs::remove_file(&tmp_bundle);
            res?;

            state.peers.insert(
                entry.host.clone(),
                PeerCacheEntry {
                    etag: entry.etag.clone(),
                    last_modified: entry.last_modified.clone(),
                    sha256: digest,
                },
            );
        }
    }

    let head = git_ok(&dir, &["rev-parse", "HEAD"])?.trim().to_owned();
    let mut pushed = false;
    let mut bytes = 0usize;

    if !pull_only
        && (force_push
            || state.last_pushed_head.as_deref() != Some(head.as_str())
            || !remote_has_self)
    {
        let tmp_out = dir
            .join(".git")
            .join(format!("memory-wiki-export-{}.bundle", std::process::id()));
        let bundle_res = (|| -> Result<Vec<u8>> {
            git_ok(
                &dir,
                &[
                    "bundle",
                    "create",
                    "--quiet",
                    &tmp_out.to_string_lossy(),
                    "--branches",
                    "--tags",
                ],
            )?;
            Ok(fs::read(&tmp_out)?)
        })();
        let _ = fs::remove_file(&tmp_out);
        let plain = bundle_res?;
        let encrypted = age_encrypt(&plain, &area.age_recipients)?;
        remote.put(name, &self_name, &encrypted)?;
        bytes = encrypted.len();
        pushed = true;
        state.last_pushed_head = Some(head.clone());
        state.last_pushed_at = Some(Timestamp::now().to_string());
    }

    save_area_sync_state(&dir, &state)?;
    Ok(AreaSyncReceipt {
        area: name.to_owned(),
        host: local_host,
        remote: remote.location(),
        pulled,
        merged,
        pushed,
        head,
        bytes,
    })
}

pub fn restore_area(
    cfg: &AppConfig,
    name: &str,
    from: Option<&str>,
    remote_override: Option<&str>,
) -> Result<AreaRestoreReceipt> {
    if cfg.default_only {
        return Err(TesseraError::Policy(
            "private areas are disabled in this environment (MEMORY_WIKI_DEFAULT_ONLY)".into(),
        ));
    }
    let area = need_area(cfg, name)?;
    let vp = vault_path_for_host(area);
    if vp.exists() {
        return Err(validation(format!(
            "area \"{name}\" already has a vault: {}",
            vp.display()
        )));
    }
    let id_cmd = area
        .age_identity
        .as_deref()
        .ok_or_else(|| validation(format!("areas.{name}.age_identity is required to restore")))?;
    let pw_cmd = area
        .passphrase
        .as_deref()
        .ok_or_else(|| validation(format!("areas.{name}.passphrase is required to restore")))?;

    let (ciphertext, source) = if let Some(path_str) = from
        && Path::new(path_str).is_file()
    {
        (fs::read(path_str)?, path_str.to_owned())
    } else {
        let remote = SyncRemote::from_area(cfg, area, remote_override)?;
        let entries = remote.list(name)?;
        if entries.is_empty() {
            return Err(validation(
                "no encrypted *.bundle.age files found on remote",
            ));
        }
        let chosen = if let Some(wanted) = from {
            let low = wanted.to_ascii_lowercase();
            entries
                .into_iter()
                .find(|e| e.host == low || e.name.to_ascii_lowercase() == low)
                .ok_or_else(|| validation(format!("no bundle for \"{wanted}\" on remote")))?
        } else {
            entries.into_iter().next().unwrap()
        };
        let bytes = remote.get(name, &chosen.name)?;
        (
            bytes,
            format!("{}/{name}/{}", remote.location(), chosen.name),
        )
    };

    let identity = read_secret_cmd(id_cmd, "age identity")?;
    let disk_secret = read_secret_cmd(pw_cmd, "passphrase")?;
    create_vault_backing(area, &disk_secret)?;

    let res = (|| -> Result<AreaRestoreReceipt> {
        attach_vault(&cfg.wiki_root, area, &disk_secret)?;
        let dir = cfg.wiki_root.join(name);
        let tmp_bundle = dir.join(format!(".restore-{}.bundle", std::process::id()));
        let dec = (|| -> Result<()> {
            age_decrypt_to_file(&ciphertext, &identity, &tmp_bundle, &dir)?;
            git_ok(&dir, &["init", "--quiet"])?;
            git_ok(&dir, &["config", "guard.exempt", "true"])?;
            git_ok(
                &dir,
                &[
                    "fetch",
                    "--quiet",
                    "--update-head-ok",
                    &tmp_bundle.to_string_lossy(),
                    "+refs/heads/*:refs/heads/*",
                    "+refs/tags/*:refs/tags/*",
                ],
            )?;
            Ok(())
        })();
        let _ = fs::remove_file(&tmp_bundle);
        dec?;

        let branches_out = git_ok(
            &dir,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        )?;
        let branches: Vec<String> = branches_out
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let branch = pick_branch(&branches)
            .ok_or_else(|| validation(format!("restored bundle for \"{name}\" had no branches")))?;
        git_ok(
            &dir,
            &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
        )?;
        git_ok(&dir, &["reset", "--hard", "--quiet", "HEAD"])?;
        let _ = fs::write(dir.join(".metadata_never_index"), "");
        let head = git_ok(&dir, &["rev-parse", "HEAD"])?.trim().to_owned();
        Ok(AreaRestoreReceipt {
            area: name.to_owned(),
            source,
            branch,
            head,
        })
    })();

    let _ = lock_area(cfg, name, true);
    if res.is_err() {
        let _ = fs::remove_dir_all(vp);
        let _ = fs::remove_file(vp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_webdav_propfind_xml() {
        let xml = r#"<?xml version="1.0"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/dav/personal/amarna.bundle.age</D:href>
            <D:propstat><D:prop><D:getetag>"abc123"</D:getetag></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/personal/readme.txt</D:href>
          </D:response>
        </D:multistatus>"#;
        let items = parse_webdav_propfind(xml);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].host, "amarna");
        assert_eq!(items[0].etag.as_deref(), Some("\"abc123\""));
    }
}
