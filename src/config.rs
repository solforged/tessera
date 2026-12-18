//! Wiki root discovery, `.tessera.yml` / `.tessera.local.yml` loading,
//! host slug normalization, area/sync/dream configuration, and hosted-agent guardrails.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::{Mapping, Value};

use crate::error::{Result, TesseraError, validation};

pub const CONFIG_FILE: &str = ".tessera.yml";
pub const LOCAL_CONFIG_FILE: &str = ".tessera.local.yml";
pub const VAULT_DIR: &str = ".vaults";
pub const NOW_LIMIT: usize = 2000;
pub const DEFAULT_SYNC_DEBOUNCE_SECS: u64 = 30;
pub const DEFAULT_SYNC_MAX_WAIT_SECS: u64 = 180;
pub const DEFAULT_STALE_PULL_SECS: u64 = 60;

pub const DEFAULT_LOCAL_PROVIDERS: &[&str] = &["llama.cpp", "lm-studio", "ollama", "local"];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum SecretSource {
    #[default]
    None,
    Literal(String),
    Command(Vec<String>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConfig {
    pub remote: Option<String>,
    pub username: SecretSource,
    pub password: Option<Vec<String>>,
    pub host: Option<String>,
    pub autocommit: bool,
    pub autocommit_source: Option<String>,
    pub auto_push: bool,
    pub debounce_secs: u64,
    pub max_wait_secs: u64,
    pub stale_pull_secs: u64,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            remote: None,
            username: SecretSource::None,
            password: None,
            host: None,
            autocommit: false,
            autocommit_source: None,
            auto_push: true,
            debounce_secs: DEFAULT_SYNC_DEBOUNCE_SECS,
            max_wait_secs: DEFAULT_SYNC_MAX_WAIT_SECS,
            stale_pull_secs: DEFAULT_STALE_PULL_SECS,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaConfig {
    pub name: String,
    /// macOS AES-256 APFS `.sparsebundle` path.
    pub image: PathBuf,
    /// Linux `gocryptfs` encrypted cipherdir path.
    pub vault: PathBuf,
    pub size: String,
    pub passphrase: Option<Vec<String>>,
    pub age_recipients: Vec<String>,
    pub age_identity: Option<Vec<String>>,
    pub sync: SyncConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DreamRole {
    Standalone,
    Primary,
    Leaf,
}

impl DreamRole {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "standalone" => Some(Self::Standalone),
            "primary" => Some(Self::Primary),
            "leaf" => Some(Self::Leaf),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::Primary => "primary",
            Self::Leaf => "leaf",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamConfig {
    pub role: DreamRole,
    pub primary: Option<String>,
    pub remote: String,
    pub model: String,
    pub thinking: Option<String>,
    pub window: String,
    pub slots: Vec<String>,
    pub exclude_paths: Vec<String>,
    pub repo_roots: Vec<String>,
    pub max_writes: usize,
    pub max_task_proposals: usize,
    pub max_card_proposals: usize,
    pub max_input_chars: usize,
    pub min_turns: usize,
}

impl Default for DreamConfig {
    fn default() -> Self {
        Self {
            role: DreamRole::Standalone,
            primary: None,
            remote: "origin".into(),
            model: "openai-codex/gpt-6.1-terra".into(),
            thinking: Some("medium".into()),
            window: "02:00-06:00".into(),
            slots: vec!["03:15".into(), "05:00".into()],
            exclude_paths: Vec::new(),
            repo_roots: vec!["~/src".into()],
            max_writes: 8,
            max_task_proposals: 5,
            max_card_proposals: 6,
            max_input_chars: 48_000,
            min_turns: 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub wiki_root: PathBuf,
    pub cache_dir: PathBuf,
    pub human: String,
    pub host: String,
    pub private_areas: BTreeSet<String>,
    pub areas: BTreeMap<String, AreaConfig>,
    pub local_providers: Vec<String>,
    pub now_limit: usize,
    pub sync: SyncConfig,
    pub dream: DreamConfig,
    pub default_only: bool,
}

impl AppConfig {
    /// Loads configuration from environment + `.tessera.yml` + `.tessera.local.yml`.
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
        let base = read_yaml_mapping(&wiki_root.join(CONFIG_FILE))?.unwrap_or_default();
        let local = read_yaml_mapping(&wiki_root.join(LOCAL_CONFIG_FILE))?.unwrap_or_default();

        let human = string_field(&local, "human")
            .or_else(|| string_field(&base, "human"))
            .unwrap_or_else(|| format!("human:{}", current_username()));

        let base_sync = parse_sync(get_map(&base, "sync"), None)?;
        let mut sync = parse_sync(get_map(&local, "sync"), Some(&base_sync))?;
        if let Some(flag) = env_bool("TESSERA_SYNC_AUTOCOMMIT") {
            sync.autocommit = flag;
        }

        let host = normalize_host(sync.host.as_deref().unwrap_or(&default_host_raw()));

        let local_providers = string_list_field(&local, "local_providers")
            .or_else(|| string_list_field(&base, "local_providers"))
            .unwrap_or_else(|| {
                DEFAULT_LOCAL_PROVIDERS
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect()
            });

        let now_limit = usize_field(&local, "now_limit")
            .or_else(|| usize_field(&base, "now_limit"))
            .unwrap_or(NOW_LIMIT)
            .max(100);

        let merged_dream = merge_mappings(get_map(&base, "dream"), get_map(&local, "dream"));
        let dream = parse_dream(merged_dream.as_ref(), &host)?;

        let mut areas = BTreeMap::new();
        let mut private_areas = BTreeSet::new();
        let mut area_names = BTreeSet::new();
        for mapping in [&base, &local] {
            if let Some(a_map) = get_map(mapping, "areas") {
                for key in a_map.keys() {
                    if let Some(name) = key.as_str()
                        && !name.is_empty()
                    {
                        area_names.insert(name.to_owned());
                    }
                }
            }
        }
        for name in area_names {
            let base_entry = get_map(&base, "areas").and_then(|m| get_map(m, &name));
            let local_entry = get_map(&local, "areas").and_then(|m| get_map(m, &name));
            let merged = merge_mappings(base_entry, local_entry).unwrap_or_default();

            let image_raw = string_field(&merged, "image")
                .unwrap_or_else(|| format!("{VAULT_DIR}/{name}.sparsebundle"));
            let vault_raw = string_field(&merged, "vault")
                .unwrap_or_else(|| format!("{VAULT_DIR}/{name}.gocryptfs"));
            let size = string_field(&merged, "size").unwrap_or_else(|| "2g".into());
            let passphrase = command_list_field(&merged, "passphrase")?;
            let age_recipients = parse_recipients(&merged)?;
            let age_identity = command_list_field(&merged, "age_identity")?;
            let area_sync_base =
                parse_sync(base_entry.and_then(|m| get_map(m, "sync")), Some(&sync))?;
            let area_sync = parse_sync(
                local_entry.and_then(|m| get_map(m, "sync")),
                Some(&area_sync_base),
            )?;

            private_areas.insert(name.clone());
            areas.insert(
                name.clone(),
                AreaConfig {
                    name,
                    image: resolve_under(&wiki_root, &image_raw),
                    vault: resolve_under(&wiki_root, &vault_raw),
                    size,
                    passphrase,
                    age_recipients,
                    age_identity,
                    sync: area_sync,
                },
            );
        }

        Ok(Self {
            wiki_root,
            cache_dir,
            human,
            host,
            private_areas,
            areas,
            local_providers,
            now_limit,
            sync,
            dream,
            default_only: detect_default_only(),
        })
    }

    pub fn area_root(&self, area: &str) -> Result<PathBuf> {
        if area == "default" {
            return Ok(self.wiki_root.clone());
        }
        if self.default_only {
            return Err(TesseraError::Policy(
                "private areas are disabled in this environment (TESSERA_DEFAULT_ONLY)".into(),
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

    pub fn undo_log_path(&self, area: &str) -> PathBuf {
        if area == "default" {
            self.cache_dir.join("undo.jsonl")
        } else {
            self.cache_dir.join(format!("undo-{area}.jsonl"))
        }
    }

    pub fn infer_actor(&self, explicit: Option<&str>) -> String {
        if let Some(actor) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            return actor.to_owned();
        }
        if let Ok(actor) = env::var("TESSERA_ACTOR") {
            let trimmed = actor.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        if env::var_os("ANTIGRAVITY_AGENT").is_some() {
            return "antigravity/cli".into();
        }
        if env::var_os("CLAUDECODE").is_some() {
            return "claude-code/cli".into();
        }
        if env::var_os("HERMES_AGENT").is_some() {
            return "hermes/cli".into();
        }
        if env::var_os("PI_CODING_AGENT_DIR").is_some() {
            return "pi/cli".into();
        }
        if env::var_os("OMP_PROFILE").is_some() {
            return "omp/cli".into();
        }
        self.human.clone()
    }
}

pub fn default_socket_path() -> Result<PathBuf> {
    if let Ok(raw) = env::var("TESSERA_SOCKET") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Ok(runtime) = env::var("XDG_RUNTIME_DIR") {
        let trimmed = runtime.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("tessera.sock"));
        }
    }
    if let Ok(state) = env::var("XDG_STATE_HOME") {
        let trimmed = state.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("tessera").join("tessera.sock"));
        }
    }
    let base =
        BaseDirs::new().ok_or_else(|| validation("could not determine user state directory"))?;
    Ok(base
        .state_dir()
        .unwrap_or_else(|| base.data_local_dir())
        .join("tessera")
        .join("tessera.sock"))
}

pub fn default_wiki_root() -> Result<PathBuf> {
    if let Ok(raw) = env::var("TESSERA_HOME") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("tessera"));
        }
    }
    let base =
        BaseDirs::new().ok_or_else(|| validation("could not determine user data directory"))?;
    Ok(base.data_local_dir().join("tessera"))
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

/// Shared XDG cache root (`hooks/`, `sync/`, `dream/`) falling back to `/tmp/tessera-cache`.
pub fn shared_cache_dir() -> PathBuf {
    default_cache_dir().unwrap_or_else(|_| PathBuf::from("/tmp/tessera-cache"))
}

pub fn home_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home);
    }
    BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_tilde(raw: &str, home: &Path) -> PathBuf {
    if raw == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

pub fn is_agent_env() -> bool {
    env::var_os("ANTIGRAVITY_AGENT").is_some()
        || env::var_os("CLAUDECODE").is_some()
        || env::var_os("HERMES_AGENT").is_some()
        || env::var_os("PI_CODING_AGENT_DIR").is_some()
        || env::var_os("OMP_PROFILE").is_some()
}

pub fn is_hosted_agent_env() -> bool {
    if env::var_os("ANTIGRAVITY_AGENT").is_some() || env::var_os("HERMES_AGENT").is_some() {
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

pub fn detect_default_only() -> bool {
    if let Ok(flag) = env::var("TESSERA_DEFAULT_ONLY") {
        let lower = flag.trim().to_ascii_lowercase();
        if lower == "1" || lower == "true" {
            return true;
        }
    }
    is_hosted_agent_env()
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
    if let Ok(val) = env::var("TESSERA_HOST") {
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

fn resolve_under(root: &Path, raw: &str) -> PathBuf {
    let p = expand_tilde(raw, &home_dir());
    if p.is_absolute() { p } else { root.join(p) }
}

fn read_yaml_mapping(path: &Path) -> Result<Option<Mapping>> {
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
        Value::Null => Ok(Some(Mapping::new())),
        Value::Mapping(map) => Ok(Some(map)),
        _ => Err(TesseraError::Yaml {
            path: path.to_path_buf(),
            message: "expected a YAML mapping".into(),
        }),
    }
}

fn get_map<'a>(map: &'a Mapping, key: &str) -> Option<&'a Mapping> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_mapping)
}

fn merge_mappings(base: Option<&Mapping>, local: Option<&Mapping>) -> Option<Mapping> {
    if base.is_none() && local.is_none() {
        return None;
    }
    let mut merged = base.cloned().unwrap_or_default();
    if let Some(loc) = local {
        for (k, v) in loc {
            merged.insert(k.clone(), v.clone());
        }
    }
    Some(merged)
}

fn string_field(map: &Mapping, key: &str) -> Option<String> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn bool_field(map: &Mapping, key: &str) -> Option<bool> {
    map.get(Value::String(key.into())).and_then(Value::as_bool)
}

fn u64_field(map: &Mapping, key: &str) -> Option<u64> {
    map.get(Value::String(key.into())).and_then(Value::as_u64)
}

fn env_bool(name: &str) -> Option<bool> {
    let raw = env::var(name).ok()?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn usize_field(map: &Mapping, key: &str) -> Option<usize> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_u64)
        .map(|n| n as usize)
}

fn string_list_field(map: &Mapping, key: &str) -> Option<Vec<String>> {
    let seq = map.get(Value::String(key.into()))?.as_sequence()?;
    let mut out = Vec::new();
    for item in seq {
        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty())
            && !out.iter().any(|x| x == s)
        {
            out.push(s.to_owned());
        }
    }
    Some(out)
}

fn command_list_field(map: &Mapping, key: &str) -> Result<Option<Vec<String>>> {
    let Some(val) = map.get(Value::String(key.into())) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(seq) = val.as_sequence() else {
        return Err(validation(format!(
            "{key} must be a command as a list of strings (never store secrets inline)"
        )));
    };
    let mut out = Vec::with_capacity(seq.len());
    for item in seq {
        let Some(s) = item.as_str().filter(|s| !s.is_empty()) else {
            return Err(validation(format!(
                "{key} must be a command as a list of non-empty strings"
            )));
        };
        out.push(s.to_owned());
    }
    if out.is_empty() {
        return Err(validation(format!("{key} must not be empty")));
    }
    Ok(Some(out))
}

fn parse_recipients(map: &Mapping) -> Result<Vec<String>> {
    let raw = map
        .get(Value::String("age_recipients".into()))
        .or_else(|| map.get(Value::String("age_recipient".into())));
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let items: Vec<String> = match val {
        Value::String(s) => vec![s.trim().to_owned()],
        Value::Sequence(seq) => seq
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_owned()))
            .collect(),
        _ => {
            return Err(validation(
                "age_recipient must be an age1... public key or list of keys",
            ));
        }
    };
    for r in &items {
        if !r.starts_with("age1")
            || r.len() < 10
            || !r
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return Err(validation(format!(
                "invalid age recipient \"{r}\" (expected age1...)"
            )));
        }
    }
    Ok(items)
}

fn parse_sync(raw: Option<&Mapping>, inherited: Option<&SyncConfig>) -> Result<SyncConfig> {
    let mut out = inherited.cloned().unwrap_or_default();
    let Some(map) = raw else {
        return Ok(out);
    };
    if let Some(r) = string_field(map, "remote") {
        out.remote = Some(r);
    }
    if let Some(val) = map.get(Value::String("username".into()))
        && !val.is_null()
    {
        match val {
            Value::String(s) if !s.trim().is_empty() => {
                out.username = SecretSource::Literal(s.trim().to_owned());
            }
            Value::Sequence(_) => {
                if let Some(cmd) = command_list_field(map, "username")? {
                    out.username = SecretSource::Command(cmd);
                }
            }
            _ => {
                return Err(validation(
                    "sync.username must be a non-empty string or command list",
                ));
            }
        }
    }
    if let Some(pw) = command_list_field(map, "password")? {
        out.password = Some(pw);
    }
    if let Some(h) = string_field(map, "host") {
        out.host = Some(normalize_host(&h));
    }
    if let Some(ac) = bool_field(map, "autocommit") {
        out.autocommit = ac;
    }
    if let Some(src) = string_field(map, "autocommit_source") {
        out.autocommit_source = Some(src);
    }
    if let Some(ap) = bool_field(map, "auto_push") {
        out.auto_push = ap;
    }
    if let Some(d) = u64_field(map, "debounce_secs") {
        out.debounce_secs = d.max(1);
    }
    if let Some(m) = u64_field(map, "max_wait_secs") {
        out.max_wait_secs = m.max(out.debounce_secs);
    } else if out.max_wait_secs < out.debounce_secs {
        out.max_wait_secs = out.debounce_secs;
    }
    if let Some(s) = u64_field(map, "stale_pull_secs") {
        out.stale_pull_secs = s;
    }
    Ok(out)
}

fn parse_dream(raw: Option<&Mapping>, host: &str) -> Result<DreamConfig> {
    let mut out = DreamConfig::default();
    let Some(map) = raw else {
        return Ok(out);
    };
    let explicit_role = match string_field(map, "role") {
        Some(r) => Some(DreamRole::parse(&r).ok_or_else(|| {
            validation(format!(
                "dream.role must be \"standalone\", \"primary\", or \"leaf\" (got \"{r}\")"
            ))
        })?),
        None => None,
    };
    if let Some(p) = string_field(map, "primary") {
        out.primary = Some(normalize_host(&p));
    }
    out.role = match explicit_role {
        Some(r) => r,
        None => match &out.primary {
            Some(p) if p == host => DreamRole::Primary,
            Some(_) => DreamRole::Leaf,
            None => DreamRole::Standalone,
        },
    };
    if let Some(r) = string_field(map, "remote") {
        out.remote = r;
    }
    if let Some(m) = string_field(map, "model") {
        out.model = m;
    }
    if let Some(val) = map.get(Value::String("thinking".into())) {
        match val {
            Value::Null => out.thinking = None,
            Value::String(s) if s.trim().is_empty() => out.thinking = None,
            Value::String(s) => out.thinking = Some(s.trim().to_owned()),
            _ => return Err(validation("dream.thinking must be a string or null")),
        }
    }
    if let Some(w) = string_field(map, "window") {
        out.window = w;
    }
    if let Some(slots) = string_list_field(map, "slots")
        && !slots.is_empty()
    {
        out.slots = slots;
    }
    if let Some(excl) = string_list_field(map, "exclude_paths") {
        out.exclude_paths = excl;
    }
    if let Some(roots) = string_list_field(map, "repo_roots") {
        out.repo_roots = roots;
    }
    if let Some(mw) = usize_field(map, "max_writes")
        && mw >= 1
    {
        out.max_writes = mw;
    }
    if let Some(mt) = usize_field(map, "max_task_proposals") {
        out.max_task_proposals = mt;
    }
    if let Some(mc) = usize_field(map, "max_card_proposals") {
        out.max_card_proposals = mc;
    }
    if let Some(mi) = usize_field(map, "max_input_chars")
        && mi >= 2000
    {
        out.max_input_chars = mi;
    }
    if let Some(mt) = usize_field(map, "min_turns") {
        out.min_turns = mt;
    }
    Ok(out)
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
    fn loads_tessera_config_and_local_overlay() {
        let tmp = TempDir::new().unwrap();
        fs::write(
            tmp.path().join(CONFIG_FILE),
            r#"human: human:admin
now_limit: 1800
areas:
  personal:
    size: 2g
    passphrase: [op, read, "op://Private/wiki/password"]
  work:
    size: 2g
dream:
  primary: sigil
  max_writes: 6
"#,
        )
        .unwrap();
        fs::write(
            tmp.path().join(LOCAL_CONFIG_FILE),
            "sync:\n  host: Amarna\n  remote: https://nas.local/dav\n",
        )
        .unwrap();

        let cfg =
            AppConfig::from_paths(tmp.path().to_path_buf(), tmp.path().join("cache")).unwrap();
        assert_eq!(cfg.human, "human:admin");
        assert_eq!(cfg.host, "amarna");
        assert_eq!(cfg.now_limit, 1800);
        assert!(cfg.private_areas.contains("personal"));
        assert!(cfg.private_areas.contains("work"));
        assert_eq!(cfg.dream.role, DreamRole::Leaf);
        assert_eq!(cfg.dream.max_writes, 6);
        assert_eq!(
            cfg.areas["personal"].sync.remote.as_deref(),
            Some("https://nas.local/dav")
        );
        assert!(!cfg.sync.autocommit);
        assert!(cfg.sync.auto_push);
        assert_eq!(cfg.sync.debounce_secs, DEFAULT_SYNC_DEBOUNCE_SECS);
        assert_eq!(cfg.sync.max_wait_secs, DEFAULT_SYNC_MAX_WAIT_SECS);
        assert_eq!(cfg.sync.stale_pull_secs, DEFAULT_STALE_PULL_SECS);
    }

    #[test]
    fn parses_git_sync_policy_and_clamps_windows() {
        let tmp = TempDir::new().unwrap();
        fs::write(
            tmp.path().join(CONFIG_FILE),
            "sync:\n  autocommit: true\n  autocommit_source: mobile\n  auto_push: false\n  debounce_secs: 45\n  max_wait_secs: 20\n  stale_pull_secs: 0\n",
        )
        .unwrap();
        let cfg =
            AppConfig::from_paths(tmp.path().to_path_buf(), tmp.path().join("cache")).unwrap();
        assert!(cfg.sync.autocommit);
        assert_eq!(cfg.sync.autocommit_source.as_deref(), Some("mobile"));
        assert!(!cfg.sync.auto_push);
        assert_eq!(cfg.sync.debounce_secs, 45);
        assert_eq!(cfg.sync.max_wait_secs, 45);
        assert_eq!(cfg.sync.stale_pull_secs, 0);
    }
}
