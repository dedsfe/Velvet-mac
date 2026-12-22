//! The phone's chat view: the whole conversation of the Claude Code running in a pane, read from
//! its transcript (~/.claude*/projects/<cwd>/<session>.jsonl), because the screen only keeps what fits.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// Which transcript belongs to which pane (checked again every so often: `/clear` starts a new one).
static CACHE: Mutex<Option<HashMap<u64, (PathBuf, Instant)>>> = Mutex::new(None);
const RECHECK: Duration = Duration::from_secs(20);
/// Read only the end of a transcript: they grow to many MB.
const TAIL: u64 = 1_500_000;

/// Claude Code names a project folder after its cwd: every character that isn't a letter or digit becomes "-".
/// macOS hands paths decomposed ("c" + combining cedilla); Claude Code sees "ç": one "-" per letter either way.
fn slug(cwd: &Path) -> String {
    let cs: Vec<char> = cwd.to_string_lossy().chars().collect();
    let mark = |c: char| ('\u{300}'..='\u{36f}').contains(&c);
    let mut out = String::new();
    for (i, &c) in cs.iter().enumerate() {
        if mark(c) {
            continue;
        }
        let accented = cs.get(i + 1).is_some_and(|&n| mark(n));
        out.push(if c.is_ascii_alphanumeric() && !accented { c } else { '-' });
    }
    out
}

fn tail(path: &Path, max: u64) -> String {
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(max);
    let _ = f.seek(SeekFrom::Start(from));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if from > 0 {
        // Started mid-line: drop the broken first line.
        s = s.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or_default();
    }
    s
}

/// The transcript of the claude in this pane: same account folder and cwd, and the one whose text
/// matches what's on the pane's screen (two claudes can share a folder).
fn find(pane: u64, cfg: &Path, cwd: &Path, screen: &[String]) -> Option<PathBuf> {
    if let Some((p, at)) = CACHE.lock().ok()?.get_or_insert_with(HashMap::new).get(&pane) {
        if at.elapsed() < RECHECK && p.exists() {
            return Some(p.clone());
        }
    }
    let dir = cfg.join("projects").join(slug(cwd));
    let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.truncate(6);
    // Pieces of what the screen shows (prompts and replies), long enough to be telling.
    let probes: Vec<String> = screen
        .iter()
        .filter_map(|l| l.strip_prefix("❯ ").or_else(|| l.strip_prefix("⏺ ")).or_else(|| l.strip_prefix("  ")))
        .map(|t| t.trim().chars().take(40).collect::<String>())
        .filter(|t| t.chars().count() >= 16 && !t.contains('…'))
        .map(|t| serde_json::to_string(&t).unwrap_or_default().trim_matches('"').to_string())
        .collect();
    let best = files
        .iter()
        .enumerate()
        .map(|(i, (_, p))| {
            let body = tail(p, 400_000);
            (probes.iter().filter(|x| body.contains(x.as_str())).count(), std::cmp::Reverse(i), p.clone())
        })
        .max()?;
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(pane, (best.2.clone(), Instant::now()));
    }
    Some(best.2)
}

fn short(s: &str, n: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > n { format!("{}…", one.chars().take(n).collect::<String>()) } else { one }
}

/// What a tool call was about, in one line: the command, the file, the pattern…
fn tool_arg(input: &serde_json::Value) -> String {
    for k in ["description", "command", "file_path", "pattern", "url", "query", "prompt", "path"] {
        if let Some(v) = input[k].as_str() {
            return short(v, 90);
        }
    }
    String::new()
}

fn result_text(c: &serde_json::Value) -> String {
    match c {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// Text Claude Code puts in a user turn that the person didn't type.
fn noise(t: &str) -> bool {
    let t = t.trim_start();
    t.is_empty() || t.starts_with("<system-reminder>") || t.starts_with("<local-command") || t.starts_with("Caveat:") || t.starts_with("[Request interrupted")
}

/// The last `n` messages: {r:"u"|"a"|"t", t, n?, o?}.
pub fn messages(pane: u64, fg: Option<(Vec<String>, Vec<(String, String)>)>, cwd: PathBuf, screen: &[String], n: usize) -> Option<Vec<serde_json::Value>> {
    let (args, env) = fg?;
    if !args.first().is_some_and(|a| a.ends_with("claude")) {
        return None;
    }
    let cfg = env
        .iter()
        .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
        .map(|(_, v)| PathBuf::from(v))
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".claude"));
    let path = find(pane, &cfg, &cwd, screen)?;
    let mut out: Vec<serde_json::Value> = Vec::new();
    let mut tools: HashMap<String, usize> = HashMap::new();
    for line in tail(&path, TAIL).lines() {
        let Ok(d) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if d["isSidechain"].as_bool() == Some(true) || d["isMeta"].as_bool() == Some(true) {
            continue;
        }
        let c = &d["message"]["content"];
        match d["type"].as_str() {
            Some("user") => match c {
                serde_json::Value::String(s) if !noise(s) => {
                    // Slash commands arrive wrapped in tags: show them as typed.
                    let t = match (s.find("<command-name>"), s.find("</command-name>")) {
                        (Some(a), Some(b)) if b > a => s[a + 14..b].to_string(),
                        _ => s.clone(),
                    };
                    out.push(serde_json::json!({ "r": "u", "t": t.trim() }));
                }
                serde_json::Value::Array(a) => {
                    for x in a {
                        match x["type"].as_str() {
                            Some("text") => {
                                let t = x["text"].as_str().unwrap_or_default();
                                if !noise(t) {
                                    out.push(serde_json::json!({ "r": "u", "t": t.trim() }));
                                }
                            }
                            Some("tool_result") => {
                                if let Some(&i) = x["tool_use_id"].as_str().and_then(|id| tools.get(id)) {
                                    let txt = result_text(&x["content"]);
                                    let o: Vec<&str> = txt.lines().filter(|l| !l.trim().is_empty()).take(12).collect();
                                    out[i]["o"] = serde_json::json!(o.join("\n"));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            Some("assistant") => {
                for x in c.as_array().into_iter().flatten() {
                    match x["type"].as_str() {
                        Some("text") => {
                            let t = x["text"].as_str().unwrap_or_default().trim();
                            if !t.is_empty() {
                                out.push(serde_json::json!({ "r": "a", "t": t }));
                            }
                        }
                        Some("tool_use") => {
                            if let Some(id) = x["id"].as_str() {
                                tools.insert(id.to_string(), out.len());
                            }
                            out.push(serde_json::json!({ "r": "t", "n": x["name"].as_str().unwrap_or("Tool"), "t": tool_arg(&x["input"]) }));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let skip = out.len().saturating_sub(n);
    Some(out.split_off(skip))
}

#[cfg(test)]
mod tests {
    #[test]
    fn slug_matches_claude_code() {
        assert_eq!(super::slug(std::path::Path::new("/Users/a/Programação/Velvet-design")), "-Users-a-Programa--o-Velvet-design");
        assert_eq!(super::slug(std::path::Path::new("/Users/a/Programac\u{327}a\u{303}o/V")), "-Users-a-Programa--o-V");
    }
}

#[cfg(test)]
mod live {
    /// VELVET_TEST_PID=<pid de um claude> cargo test chat::live -- --nocapture
    #[test]
    fn reads_a_real_pane() {
        let Ok(pid) = std::env::var("VELVET_TEST_PID") else { return };
        let pid: i32 = pid.parse().unwrap();
        let fg = crate::terminal::proc_args_env(pid);
        let cwd = crate::terminal::proc_cwd(pid).unwrap();
        let m = super::messages(pid as u64, fg, cwd, &[], 8).expect("no transcript");
        for x in &m {
            println!("{} | {} | {}", x["r"], x["n"], x["t"].as_str().unwrap_or("").chars().take(90).collect::<String>());
        }
        assert!(!m.is_empty());
    }
}
