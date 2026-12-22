//! Reads Claude Code's own conversation log (the .jsonl it writes per session),
//! so "copy" can hand you the last N messages, clean: what you said, what it said.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Every Claude config folder on this Mac: $CLAUDE_CONFIG_DIR, ~/.claude, and
/// multi-account setups like ~/.claude-accounts/<name>.
fn config_dirs() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut v = vec![];
    if let Ok(d) = std::env::var("CLAUDE_CONFIG_DIR") {
        v.push(PathBuf::from(d));
    }
    v.push(home.join(".claude"));
    for e in std::fs::read_dir(&home).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with(".claude") || name == ".claude" || !e.path().is_dir() {
            continue;
        }
        v.push(e.path());
        for sub in std::fs::read_dir(e.path()).into_iter().flatten().flatten() {
            if sub.path().join("projects").is_dir() {
                v.push(sub.path());
            }
        }
    }
    v.retain(|d| d.join("projects").is_dir());
    v.dedup();
    v
}

/// Claude names a project's folder after its path, every non-alphanumeric char → '-'.
fn slug(cwd: &Path) -> String {
    cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Newest conversation for this folder, if it was written to after `since`.
pub fn latest(cwd: &Path, since: SystemTime) -> Option<PathBuf> {
    let s = slug(cwd);
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for d in config_dirs() {
        for e in std::fs::read_dir(d.join("projects").join(&s)).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "jsonl") {
                continue;
            }
            let Some(m) = e.metadata().ok().and_then(|m| m.modified().ok()) else { continue };
            if m >= since && best.as_ref().is_none_or(|b| m > b.0) {
                best = Some((m, p));
            }
        }
    }
    best.map(|b| b.1)
}

fn text_of(content: &serde_json::Value) -> String {
    match content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) => items
            .iter()
            .filter(|i| i["type"] == "text")
            .filter_map(|i| i["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The last `n` messages as plain text, oldest first.
pub fn last_messages(file: &Path, n: usize) -> Option<String> {
    let raw = std::fs::read_to_string(file).ok()?;
    let mut msgs: Vec<(bool, String)> = vec![];
    for line in raw.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let user = match v["type"].as_str() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        if v["isMeta"] == true || v["isSidechain"] == true {
            continue;
        }
        let text = text_of(&v["message"]["content"]);
        let text = text.trim();
        // Tool results, slash-command echoes and system notes aren't "the conversation".
        if text.is_empty() || text.starts_with('<') || text.starts_with("[Request interrupted") {
            continue;
        }
        match msgs.last_mut() {
            Some((u, t)) if *u == user => {
                t.push_str("\n\n");
                t.push_str(text);
            }
            _ => msgs.push((user, text.to_string())),
        }
    }
    if msgs.is_empty() {
        return None;
    }
    let from = msgs.len().saturating_sub(n);
    let out: Vec<String> = msgs[from..].iter().map(|(u, t)| format!("{}:\n{}", if *u { "Eu" } else { "Claude" }, t)).collect();
    Some(out.join("\n\n---\n\n") + "\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_a_real_log() {
        let Ok(f) = std::env::var("VELVET_TEST_LOG") else { return };
        let t = super::last_messages(std::path::Path::new(&f), 4).expect("messages");
        println!("=====\n{}", t.chars().take(1200).collect::<String>());
    }
}
