//! Off-hours window check, AC power check, and cross-platform dream scheduling
//! (macOS `launchd` LaunchAgent + Linux `systemd --user` timers).

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use jiff::Zoned;

use crate::config::{AppConfig, DreamRole, home_dir};
use crate::dream::harvest::dream_cache_dir;
use crate::error::{Result, validation};
use crate::git_sync::ScheduleStatus;

pub const DREAM_LAUNCH_AGENT_LABEL: &str = "io.sowilo.memory-wiki.dream";
pub const DREAM_SYSTEMD_UNIT: &str = "tessera-dream";
pub const DEFAULT_LEAF_INTERVAL: u64 = 3600;

fn hhmm_to_minutes(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.parse().ok()?;
    (hh < 24 && mm < 60).then_some(hh * 60 + mm)
}

/// True when local wall-clock time falls inside `[start, end)` of `"HH:MM-HH:MM"`.
pub fn in_off_hours_window(window: &str) -> bool {
    let Some((start_s, end_s)) = window.split_once('-') else {
        return true;
    };
    let (Some(start), Some(end)) = (hhmm_to_minutes(start_s), hhmm_to_minutes(end_s)) else {
        return true;
    };
    let now = Zoned::now();
    let cur = (now.hour() as u32) * 60 + (now.minute() as u32);
    if start == end {
        true
    } else if start < end {
        cur >= start && cur < end
    } else {
        cur >= start || cur < end
    }
}

pub fn check_ac_power() -> (bool, String) {
    if !cfg!(target_os = "macos") {
        return (true, "non-macOS".into());
    }
    let Ok(out) = Command::new("pmset").args(["-g", "batt"]).output() else {
        return (true, "pmset unavailable".into());
    };
    if !out.status.success() {
        return (true, "pmset unavailable".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if text.to_ascii_lowercase().contains("battery power") {
        (false, "Battery Power".into())
    } else if text.to_ascii_lowercase().contains("ac power") {
        (true, "AC Power".into())
    } else {
        (true, "no battery".into())
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn build_schedule_path() -> String {
    let home = home_dir();
    let mut parts: Vec<String> = vec![
        home.join(".local/share/mise/shims")
            .to_string_lossy()
            .into_owned(),
        home.join(".local/bin").to_string_lossy().into_owned(),
    ];
    if let Ok(existing) = std::env::var("PATH") {
        for p in existing.split(':').filter(|p| !p.is_empty()) {
            if !parts.iter().any(|x| x == p) {
                parts.push(p.to_owned());
            }
        }
    }
    for fallback in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        if !parts.iter().any(|x| x == fallback) {
            parts.push(fallback.to_owned());
        }
    }
    parts.join(":")
}

fn systemd_user_dir() -> PathBuf {
    home_dir().join(".config/systemd/user")
}

fn launch_agent_plist() -> PathBuf {
    home_dir().join(format!(
        "Library/LaunchAgents/{DREAM_LAUNCH_AGENT_LABEL}.plist"
    ))
}

pub fn dream_schedule_status() -> ScheduleStatus {
    if cfg!(target_os = "macos") {
        let path = launch_agent_plist();
        let installed = path.exists();
        let loaded = installed
            && Command::new("launchctl")
                .args(["list", DREAM_LAUNCH_AGENT_LABEL])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
        ScheduleStatus {
            backend: "launchd".into(),
            label: DREAM_LAUNCH_AGENT_LABEL.into(),
            path,
            installed,
            loaded,
        }
    } else {
        let path = systemd_user_dir().join(format!("{DREAM_SYSTEMD_UNIT}.timer"));
        let installed = path.exists();
        let loaded = installed
            && Command::new("systemctl")
                .args([
                    "--user",
                    "is-active",
                    "--quiet",
                    &format!("{DREAM_SYSTEMD_UNIT}.timer"),
                ])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        ScheduleStatus {
            backend: "systemd".into(),
            label: format!("{DREAM_SYSTEMD_UNIT}.timer"),
            path,
            installed,
            loaded,
        }
    }
}

pub fn install_dream_schedule(
    cfg: &AppConfig,
    role: DreamRole,
    leaf_interval: u64,
) -> Result<ScheduleStatus> {
    if leaf_interval < 300 {
        return Err(validation("--interval must be at least 300 seconds"));
    }
    let bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tessera"));
    if cfg!(target_os = "macos") {
        let plist_path = launch_agent_plist();
        if let Some(p) = plist_path.parent() {
            fs::create_dir_all(p)?;
        }
        let log_path = dream_cache_dir().join("launchd.log");
        fs::create_dir_all(dream_cache_dir())?;
        let sched_xml = if role == DreamRole::Leaf {
            format!("\t<key>StartInterval</key><integer>{leaf_interval}</integer>")
        } else {
            let dicts: Vec<String> = cfg
                .dream
                .slots
                .iter()
                .filter_map(|s| {
                    let (h, m) = s.split_once(':')?;
                    Some(format!(
                        "\t\t<dict><key>Hour</key><integer>{}</integer><key>Minute</key><integer>{}</integer></dict>",
                        h.trim().parse::<u32>().ok()?,
                        m.trim().parse::<u32>().ok()?
                    ))
                })
                .collect();
            format!(
                "\t<key>StartCalendarInterval</key><array>\n{}\n\t</array>",
                dicts.join("\n")
            )
        };
        let path_env = build_schedule_path();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n\
             \t<key>Label</key><string>{DREAM_LAUNCH_AGENT_LABEL}</string>\n\
             \t<key>ProgramArguments</key><array>\n\
             \t\t<string>{}</string>\n\t\t<string>dream</string>\n\t\t<string>run</string>\n\
             \t</array>\n{sched_xml}\n\
             \t<key>EnvironmentVariables</key><dict>\n\
             \t\t<key>PATH</key><string>{}</string>\n\
             \t\t<key>MEMORY_WIKI_DEFAULT_ONLY</key><string>1</string>\n\
             \t\t<key>GIT_TERMINAL_PROMPT</key><string>0</string>\n\
             \t\t<key>MEMORY_WIKI_HOME</key><string>{}</string>\n\
             \t</dict>\n\
             \t<key>StandardOutPath</key><string>{}</string>\n\
             \t<key>StandardErrorPath</key><string>{}</string>\n\
             </dict>\n</plist>\n",
            xml_escape(&bin.to_string_lossy()),
            xml_escape(&path_env),
            xml_escape(&cfg.wiki_root.to_string_lossy()),
            xml_escape(&log_path.to_string_lossy()),
            xml_escape(&log_path.to_string_lossy()),
        );
        fs::write(&plist_path, plist)?;
        let _ = Command::new("launchctl")
            .args(["unload", &plist_path.to_string_lossy()])
            .output();
        let _ = Command::new("launchctl")
            .args(["load", "-w", &plist_path.to_string_lossy()])
            .output();
    } else {
        let dir = systemd_user_dir();
        fs::create_dir_all(&dir)?;
        let path_env = build_schedule_path();
        let service = format!(
            "[Unit]\nDescription=Tessera 3-pillar overnight dream ({})\n\n\
             [Service]\nType=oneshot\n\
             Environment=\"PATH={path_env}\"\n\
             Environment=MEMORY_WIKI_DEFAULT_ONLY=1\n\
             Environment=GIT_TERMINAL_PROMPT=0\n\
             Environment=MEMORY_WIKI_HOME={}\n\
             ExecStart={} dream run --role {}\n",
            role.as_str(),
            cfg.wiki_root.display(),
            bin.display(),
            role.as_str(),
        );
        let timer_rules = if role == DreamRole::Leaf {
            format!("OnBootSec=5min\nOnUnitActiveSec={leaf_interval}s")
        } else {
            cfg.dream
                .slots
                .iter()
                .map(|slot| format!("OnCalendar=*-*-* {slot}:00"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let timer = format!(
            "[Unit]\nDescription=Schedule Tessera overnight dream\n\n\
             [Timer]\n{timer_rules}\nPersistent=true\n\n\
             [Install]\nWantedBy=timers.target\n"
        );
        fs::write(dir.join(format!("{DREAM_SYSTEMD_UNIT}.service")), service)?;
        fs::write(dir.join(format!("{DREAM_SYSTEMD_UNIT}.timer")), timer)?;
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        let _ = Command::new("systemctl")
            .args([
                "--user",
                "enable",
                "--now",
                &format!("{DREAM_SYSTEMD_UNIT}.timer"),
            ])
            .output();
    }
    Ok(dream_schedule_status())
}

pub fn uninstall_dream_schedule() -> Result<bool> {
    if cfg!(target_os = "macos") {
        let plist = launch_agent_plist();
        let _ = Command::new("launchctl")
            .args(["unload", &plist.to_string_lossy()])
            .output();
        let existed = plist.exists();
        let _ = fs::remove_file(plist);
        Ok(existed)
    } else {
        let dir = systemd_user_dir();
        let timer = dir.join(format!("{DREAM_SYSTEMD_UNIT}.timer"));
        let service = dir.join(format!("{DREAM_SYSTEMD_UNIT}.service"));
        let _ = Command::new("systemctl")
            .args([
                "--user",
                "disable",
                "--now",
                &format!("{DREAM_SYSTEMD_UNIT}.timer"),
            ])
            .output();
        let existed = timer.exists() || service.exists();
        let _ = fs::remove_file(timer);
        let _ = fs::remove_file(service);
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        Ok(existed)
    }
}
