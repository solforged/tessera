//! Wiki root discovery, `.memory-wiki.yml` / `.memory-wiki.local.yml` loading,
//! host slug normalization, and hosted-agent private-area guardrails.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use directories::BaseDirs;
use serde_yaml_ng::Value;

use crate::error::{Result, TesseraError, validation};

pub const CONFIG_FILE: &str = ".memory-wiki.yml";
pub const LEGACY_CONFIG_FILE: &str = ".llm-wiki.yml";
pub const LOCAL_CONFIG_FILE: &str = ".memory-wiki.local.yml";

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub wiki_root: PathBuf,
    pub cache_dir: PathBuf,
    pub human: String,
    pub host: String,
    pub private_areas: BTreeSet<String>,
    pub default_only: bool,
}

impl AppConfig {
    /// Loads configuration from environment + `.memory-wiki.yml` + `.memory-wiki.local.yml`.
    pub fn load(
        wiki_root_override: Option<&Path>,
        cache_dir_override: Option<&Path>,
    ) -> Result<Self> {
        let wiki_root = match wiki_root_override {
            Some(p) => p.to_path_buf(),
            None => default_wiki_root()?,
        };
        let cache_dir = match cache_dir_override {
            Some(p) => p.to_path_buf(),
            None => default_cache_dir()?,
        };
        Self::from_paths(wiki_root, cache_dir)
    }

    pub fn from_paths(wiki_root: PathBuf, cache_dir: PathBuf) -> Result<Self> {
        let base = read_yaml_mapping(&wiki_root.join(CONFIG_FILE))?
            .or(read_yaml_mapping(&wiki_root.join(LEGACY_CONFIG_FILE))?)
            .unwrap_or_default();
        let local = read_yaml_mapping(&wiki_root.join(LOCAL_CONFIG_FILE))?.unwrap_or_default();

        let human = string_field(&local, "human")
            .or_else(|| string_field(&base, "human"))
            .unwrap_or_else(|| format!("human:{}", current_username()));

        let config_host = nested_string_field(&local, "sync", "host")
            .or_else(|| nested_string_field(&base, "sync", "host"));
        let host = normalize_host(config_host.as_deref().unwrap_or(&default_host_raw()));

        let mut private_areas = BTreeSet::new();
        for mapping in [&base, &local] {
            if let Some(Value::Mapping(areas)) = mapping.get(Value::String("areas".into())) {
                for key in areas.keys() {
                    if let Some(name) = key.as_str()
                        && !name.is_empty()
                    {
                        private_areas.insert(name.to_owned());
                    }
                }
            }
        }

        Ok(Self {
            wiki_root,
            cache_dir,
            human,
            host,
            private_areas,
            default_only: detect_default_only(),
        })
    }

    pub fn area_root(&self, area: &str) -> Result<PathBuf> {
        if area == "default" {
            return Ok(self.wiki_root.clone());
        }
        if self.default_only {
            return Err(TesseraError::Policy(
                "private areas are disabled in this environment (MEMORY_WIKI_DEFAULT_ONLY)".into(),
            ));
        }
        if !self.private_areas.contains(area) {
            return Err(validation(format!("unknown area \"{area}\"")));
        }
        Ok(self.wiki_root.join(area))
    }

    pub fn index_db_path(&self, area: &str) -> PathBuf {
        if area == "default" {
            self.cache_dir.join("index.db")
        } else {
            self.cache_dir.join(format!("index-{area}.db"))
        }
    }
}

pub fn default_wiki_root() -> Result<PathBuf> {
    if let Ok(raw) = env::var("MEMORY_WIKI_HOME") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("memory-wiki"));
        }
    }
    let base =
        BaseDirs::new().ok_or_else(|| validation("could not determine user data directory"))?;
    Ok(base.data_local_dir().join("memory-wiki"))
}

pub fn default_cache_dir() -> Result<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CACHE_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("tessera"));
        }
    }
    let base =
        BaseDirs::new().ok_or_else(|| validation("could not determine user cache directory"))?;
    Ok(base.cache_dir().join("tessera"))
}

pub fn detect_default_only() -> bool {
    if let Ok(flag) = env::var("MEMORY_WIKI_DEFAULT_ONLY") {
        let lower = flag.trim().to_ascii_lowercase();
        if lower == "1" || lower == "true" {
            return true;
        }
    }
    if env::var_os("ANTIGRAVITY_AGENT").is_some() {
        return true;
    }
    if env::var_os("CLAUDECODE").is_some() {
        let base_url = env::var("ANTHROPIC_BASE_URL").unwrap_or_default();
        if !is_loopback_url(&base_url) {
            return true;
        }
    }
    false
}

pub fn is_loopback_url(url: &str) -> bool {
    let trimmed = url.trim();
    let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .map(|s| format!("{s}]"))
            .unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or("").to_owned()
    };
    let lower = host.to_ascii_lowercase();
    lower == "localhost" || lower == "[::1]" || lower.starts_with("127.")
}

fn current_username() -> String {
    env::var("USER")
        .or_else(|_| env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".into())
}

fn default_host_raw() -> String {
    if let Ok(val) = env::var("MEMORY_WIKI_HOST") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Ok(name) = fs::read_to_string("/etc/hostname") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    env::var("HOSTNAME").unwrap_or_else(|_| "host".into())
}

pub fn normalize_host(raw: &str) -> String {
    let stripped = raw
        .trim()
        .strip_suffix(".local")
        .or_else(|| raw.trim().strip_suffix(".LOCAL"))
        .unwrap_or(raw.trim());
    let first = stripped.split('.').next().unwrap_or("");
    let mut out = String::new();
    let mut last_dash = false;
    for ch in first.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let clean = out.trim_matches('-');
    if clean.is_empty() {
        "host".into()
    } else {
        clean.to_owned()
    }
}

fn read_yaml_mapping(path: &Path) -> Result<Option<serde_yaml_ng::Mapping>> {
    let raw = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(TesseraError::Io(err)),
    };
    let val: Value = serde_yaml_ng::from_str(&raw).map_err(|err| TesseraError::Yaml {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;
    match val {
        Value::Null => Ok(Some(serde_yaml_ng::Mapping::new())),
        Value::Mapping(map) => Ok(Some(map)),
        _ => Err(TesseraError::Yaml {
            path: path.to_path_buf(),
            message: "expected a YAML mapping".into(),
        }),
    }
}

fn string_field(map: &serde_yaml_ng::Mapping, key: &str) -> Option<String> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn nested_string_field(map: &serde_yaml_ng::Mapping, section: &str, key: &str) -> Option<String> {
    let sub = map
        .get(Value::String(section.into()))
        .and_then(Value::as_mapping)?;
    string_field(sub, key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn host_normalization_and_loopback_check() {
        assert_eq!(normalize_host("Amarna.local"), "amarna");
        assert_eq!(normalize_host("sigil.tailnet.ts.net"), "sigil");
        assert_eq!(normalize_host("  "), "host");
        assert!(is_loopback_url("http://127.0.0.1:8080/v1"));
        assert!(is_loopback_url("http://localhost:11434"));
        assert!(is_loopback_url("http://[::1]:8000"));
        assert!(!is_loopback_url("https://api.anthropic.com"));
        assert!(!is_loopback_url(""));
    }

    #[test]
    fn loads_memory_wiki_config_and_local_overlay() {
        let tmp = TempDir::new().unwrap();
        fs::write(
            tmp.path().join(CONFIG_FILE),
            "human: human:admin\nareas:\n  personal:\n    size: 2g\n  work:\n    size: 2g\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join(LOCAL_CONFIG_FILE),
            "sync:\n  host: Amarna\n",
        )
        .unwrap();

        let cfg =
            AppConfig::from_paths(tmp.path().to_path_buf(), tmp.path().join("cache")).unwrap();
        assert_eq!(cfg.human, "human:admin");
        assert_eq!(cfg.host, "amarna");
        assert!(cfg.private_areas.contains("personal"));
        assert!(cfg.private_areas.contains("work"));
    }
}
