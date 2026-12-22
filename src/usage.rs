//! Claude Code usage, read from the local session logs (~/.claude/projects/**.jsonl).
//! Nothing leaves the machine: we only count the tokens Claude Code already wrote down.

use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default)]
pub struct Usage {
    /// Tokens in the current 5-hour window, and when that window ends (unix secs).
    pub window: u64,
    pub window_reset: Option<u64>,
    /// Busiest 5-hour window of the last two weeks (the bar's 100%).
    pub window_peak: u64,
    pub week: u64,
    pub last_week: u64,
    pub week_top: u64,
    pub last_week_top: u64,
    pub clock: String,
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let i = line.find(key)? + key.len();
    let rest = &line[i..];
    let end = rest.find(['"', ',', '}']).unwrap_or(rest.len());
    Some(&rest[..end])
}

fn num(line: &str, key: &str) -> u64 {
    field(line, key).and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// "2026-11-11T13:06:18.360Z" → unix seconds.
fn parse_ts(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hh, mm, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + hh * 3600 + mm * 60 + ss) as u64)
}

fn logs_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    std::env::var("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|_| home.join(".claude")).join("projects")
}

fn walk(dir: &Path, since: SystemTime, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            walk(&p, since, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") && meta.modified().is_ok_and(|m| m >= since) {
            out.push(p);
        }
    }
}

/// Claude's config folder Velvet itself would use (no pane says otherwise).
pub fn default_claude_dir() -> PathBuf {
    let d = logs_dir();
    let d = d.parent().map(Path::to_path_buf).unwrap_or(d);
    if d.join("projects").is_dir() { d } else { PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".claude") }
}

/// "~/.claude" → "Main", "~/.claude-conta2" → "conta2", "~/.claude-contas/ana" → "ana".
pub fn account_label(dir: &Path) -> String {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match name.as_str() {
        ".claude" | ".codex" => "Main".into(),
        n => n.trim_start_matches(".claude-").trim_start_matches(".codex-").trim_start_matches('.').to_string(),
    }
}

pub fn compute(config_dir: &Path) -> Usage {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let since = SystemTime::now() - Duration::from_secs(14 * 86400);
    let mut files = vec![];
    walk(&config_dir.join("projects"), since, &mut files);

    let mut seen = HashSet::new();
    let mut events: Vec<(u64, u64, bool)> = vec![];
    for f in files {
        let Ok(file) = std::fs::File::open(&f) else { continue };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if !line.contains("\"output_tokens\"") {
                continue;
            }
            let Some(ts) = field(&line, "\"timestamp\":\"").and_then(parse_ts) else { continue };
            if ts + 14 * 86400 < now {
                continue;
            }
            // Each content block repeats its message's usage; count every message once.
            if let Some(id) = field(&line, "\"id\":\"msg_") {
                if !seen.insert(id.to_string()) {
                    continue;
                }
            }
            let tokens = num(&line, "\"input_tokens\":") + num(&line, "\"output_tokens\":") + num(&line, "\"cache_creation_input_tokens\":");
            let model = field(&line, "\"model\":\"").unwrap_or("");
            let top = model.contains("opus") || model.contains("fable");
            events.push((ts, tokens, top));
        }
    }
    events.sort_by_key(|e| e.0);

    let mut u = Usage::default();
    // 5-hour windows start at the hour of the first message after the previous one ended.
    let mut start: Option<u64> = None;
    let mut acc = 0u64;
    for &(ts, tokens, top) in &events {
        if start.is_none_or(|s| ts >= s + 5 * 3600) {
            u.window_peak = u.window_peak.max(acc);
            start = Some(ts - ts % 3600);
            acc = 0;
        }
        acc += tokens;
        if ts + 7 * 86400 >= now {
            u.week += tokens;
            if top {
                u.week_top += tokens;
            }
        } else {
            u.last_week += tokens;
            if top {
                u.last_week_top += tokens;
            }
        }
    }
    u.window_peak = u.window_peak.max(acc);
    if let Some(s) = start {
        if now < s + 5 * 3600 {
            u.window = acc;
            u.window_reset = Some(s + 5 * 3600);
        }
    }
    u.clock = std::process::Command::new("date")
        .arg("+%H:%M")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    u
}

pub fn fmt_tokens(n: u64) -> String {
    match n {
        0..1_000 => format!("{n}"),
        1_000..1_000_000 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}

pub fn resets_in(reset: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let left = reset.saturating_sub(now);
    let (h, m) = (left / 3600, (left % 3600) / 60);
    if h > 0 { format!("Resets in {h}h {m:02}m") } else { format!("Resets in {m} min") }
}

/// Codex writes its real plan limits (percent used, reset time) into each session log.
#[derive(Clone, Default)]
pub struct Codex {
    /// (percent used, window in minutes, resets at unix secs)
    pub primary: Option<(f64, u64, u64)>,
    pub secondary: Option<(f64, u64, u64)>,
    pub week: u64,
    pub plan: String,
}

fn limit(v: &serde_json::Value) -> Option<(f64, u64, u64)> {
    Some((v["used_percent"].as_f64()?, v["window_minutes"].as_u64().unwrap_or(0), v["resets_at"].as_u64().unwrap_or(0)))
}

pub fn compute_codex(home: &Path) -> Codex {
    let since = SystemTime::now() - Duration::from_secs(7 * 86400);
    let mut files = vec![];
    walk(&home.join("sessions"), since, &mut files);
    files.sort_by_key(|f| f.metadata().and_then(|m| m.modified()).ok());
    let mut c = Codex::default();
    for f in &files {
        let Ok(file) = std::fs::File::open(f) else { continue };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if !line.contains("\"token_count\"") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            let p = &v["payload"];
            c.week += p["info"]["last_token_usage"]["total_tokens"].as_u64().unwrap_or(0);
            let rl = &p["rate_limits"];
            if rl.is_object() {
                // Files are oldest → newest, so the last one seen is the current state.
                c.primary = limit(&rl["primary"]);
                c.secondary = limit(&rl["secondary"]);
                c.plan = rl["plan_type"].as_str().unwrap_or("").to_string();
            }
        }
    }
    c
}

pub fn window_name(minutes: u64) -> String {
    match minutes {
        0 => "Limit".into(),
        m if m < 60 * 24 => format!("{}-hour window", m / 60),
        m if m <= 60 * 24 * 7 => "Weekly limit".into(),
        _ => "Monthly limit".into(),
    }
}

/// Claude's real plan limits, the same numbers `/usage` shows: percent used and
/// when each window resets (unix secs). Asks Anthropic with the account's own login.
#[derive(Clone, Copy, Default)]
pub struct Limits {
    pub five: Option<(f64, u64)>,
    pub week: Option<(f64, u64)>,
}

fn sh(cmd: &str, args: &[&str]) -> Option<String> {
    let o = std::process::Command::new(cmd).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Keychain item Claude Code keeps the login of this config folder in.
fn keychain_services(dir: &Path) -> Vec<String> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let d = dir.to_string_lossy().to_string();
    let hashed = {
        use std::io::Write;
        let mut c = std::process::Command::new("/usr/bin/shasum")
            .args(["-a", "256"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .ok();
        c.as_mut().and_then(|p| p.stdin.take()).map(|mut i| i.write_all(d.as_bytes()));
        c.and_then(|p| p.wait_with_output().ok())
            .map(|o| String::from_utf8_lossy(&o.stdout).chars().take(8).collect::<String>())
            .map(|h| format!("Claude Code-credentials-{h}"))
    };
    let plain = "Claude Code-credentials".to_string();
    let mut v = vec![];
    if dir == home.join(".claude") {
        v.push(plain.clone());
    }
    v.extend(hashed);
    if !v.contains(&plain) {
        v.push(plain);
    }
    v
}

pub fn claude_limits(dir: &Path) -> Option<Limits> {
    let token = keychain_services(dir).into_iter().find_map(|s| {
        let raw = sh("/usr/bin/security", &["find-generic-password", "-s", &s, "-w"])?;
        let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
        v["claudeAiOauth"]["accessToken"].as_str().map(str::to_string)
    })?;
    let auth = format!("Authorization: Bearer {token}");
    let body = sh(
        "/usr/bin/curl",
        &["-sf", "-m", "8", "https://api.anthropic.com/api/oauth/usage", "-H", &auth, "-H", "anthropic-beta: oauth-2025-04-20"],
    )?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    let win = |k: &str| {
        let w = &v[k];
        Some((w["utilization"].as_f64()?, w["resets_at"].as_str().and_then(parse_ts).unwrap_or(0)))
    };
    let l = Limits { five: win("five_hour"), week: win("seven_day") };
    (l.five.is_some() || l.week.is_some()).then_some(l)
}

/// "Resets in 6d 4h" for long windows, the short form otherwise.
pub fn resets_in_long(reset: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let left = reset.saturating_sub(now);
    if left >= 86400 { format!("Resets in {}d {}h", left / 86400, (left % 86400) / 3600) } else { resets_in(reset) }
}
