//! Remembers what was open, so quitting (or a crash) doesn't lose anything:
//! workspaces, splits, folders, and the agent conversation each pane was in.
//! Lives at ~/.config/velvet/session.json, rewritten whenever something changes.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::layout::{Dir, Node};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// `VELVET_STATE` points somewhere else (tests). A throwaway instance started
/// with `VELVET_CMD` neither restores nor overwrites the real session.
fn path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("VELVET_STATE") {
        return Some(PathBuf::from(p));
    }
    std::env::var("VELVET_CMD").is_err().then(|| home().join(".config/velvet/session.json"))
}

pub fn load() -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path()?).ok()?).ok()
}

pub fn save(body: &str) {
    let Some(p) = path() else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // Write beside it, then swap: a kill mid-write never leaves half a file.
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(tmp, p);
    }
}

/// The split tree, with panes named by their position in `ids`.
pub fn node_to_json(n: &Node, ids: &[u64]) -> Value {
    match n {
        Node::Leaf(id) => json!(ids.iter().position(|i| i == id)),
        Node::Split { dir, ratio, a, b } => json!({
            "dir": if *dir == Dir::Row { "row" } else { "col" },
            "ratio": ratio,
            "a": node_to_json(a, ids),
            "b": node_to_json(b, ids),
        }),
    }
}

/// Back to a tree. Panes that didn't come back (id 0) give their space to the sibling.
pub fn node_from_json(v: &Value, ids: &[u64]) -> Option<Node> {
    if let Some(i) = v.as_u64() {
        return ids.get(i as usize).filter(|id| **id != 0).map(|id| Node::Leaf(*id));
    }
    if !v.is_object() {
        return None;
    }
    let dir = if v["dir"] == "col" { Dir::Col } else { Dir::Row };
    let ratio = (v["ratio"].as_f64().unwrap_or(0.5) as f32).clamp(0.12, 0.88);
    match (node_from_json(&v["a"], ids), node_from_json(&v["b"], ids)) {
        (Some(a), Some(b)) => Some(Node::Split { dir, ratio, a: Box::new(a), b: Box::new(b) }),
        (Some(n), None) | (None, Some(n)) => Some(n),
        (None, None) => None,
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Flags worth carrying into the resumed run. Everything else (the first prompt,
/// an old --resume) is dropped: replaying a prompt would send it again.
fn keep(args: &[String], plain: &[&str], valued: &[&str]) -> Vec<String> {
    let mut out = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if plain.contains(&a) || valued.iter().any(|f| a.starts_with(&format!("{f}="))) {
            out.push(quote(a));
        } else if valued.contains(&a) && i + 1 < args.len() {
            out.push(quote(a));
            out.push(quote(&args[i + 1]));
            i += 1;
        }
        i += 1;
    }
    out
}

/// The command that brings an agent back in the conversation it was having, and
/// the folder it has to run in. `args` is exec path + argv, as `proc_args_env` gives it.
pub fn resume_cmd(agent: &str, pid: i32, args: &[String], env: &[(String, String)]) -> (String, Option<PathBuf>) {
    let var = |k: &str| env.iter().find(|e| e.0 == k).map(|e| e.1.clone());
    let at = args.iter().take(3).rposition(|a| a.rsplit('/').next().unwrap_or(a).starts_with(agent)).unwrap_or(1);
    let rest = args.get(at + 1..).unwrap_or(&[]);
    match agent {
        "claude" => {
            let dir = var("CLAUDE_CONFIG_DIR");
            let base = dir.clone().map(PathBuf::from).unwrap_or_else(|| home().join(".claude"));
            // Claude Code keeps a card per running process: which conversation, which folder.
            let card: Value = std::fs::read_to_string(base.join(format!("sessions/{pid}.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            let id = card["sessionId"].as_str().filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
            let cwd = card["cwd"].as_str().map(PathBuf::from);
            // Only resume what was actually written down (a session with no message has no log).
            let logged = |id: &str| std::fs::read_dir(base.join("projects")).into_iter().flatten().flatten().any(|p| p.path().join(format!("{id}.jsonl")).is_file());
            let mut cmd = dir.map(|d| format!("CLAUDE_CONFIG_DIR={} ", quote(&d))).unwrap_or_default();
            cmd.push_str("claude");
            for f in keep(rest, &["--dangerously-skip-permissions", "--verbose", "--chrome"], &["--model", "--permission-mode", "--add-dir"]) {
                cmd.push(' ');
                cmd.push_str(&f);
            }
            match id {
                Some(id) if logged(id) => cmd.push_str(&format!(" --resume {id}")),
                Some(_) => {}
                // No card although this Claude writes them: it isn't saving this conversation
                // (nested session, transcripts off). "--continue" would grab some *other*
                // conversation from the folder, so start clean instead.
                None if base.join("sessions").is_dir() => {}
                // An older Claude Code, before the cards: the folder's latest is the best guess.
                None => cmd.push_str(" --continue"),
            }
            (cmd, cwd)
        }
        "codex" => {
            let prefix = var("CODEX_HOME").map(|d| format!("CODEX_HOME={} ", quote(&d))).unwrap_or_default();
            (format!("{prefix}codex resume --last"), None)
        }
        "opencode" => ("opencode --continue".into(), None),
        "cursor-agent" => ("cursor-agent resume".into(), None),
        other => (other.to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_round_trips() {
        let ids = [7, 9, 12];
        let mut n = Node::Leaf(7);
        n.split(7, 9, Dir::Row, true);
        n.split(9, 12, Dir::Col, true);
        let back = node_from_json(&node_to_json(&n, &ids), &[21, 22, 23]).unwrap();
        let mut v = vec![];
        back.leaves(&mut v);
        assert_eq!(v, vec![21, 22, 23]);
        // A pane that failed to come back leaves no hole.
        let back = node_from_json(&node_to_json(&n, &ids), &[21, 0, 23]).unwrap();
        let mut v = vec![];
        back.leaves(&mut v);
        assert_eq!(v, vec![21, 23]);
    }

    #[test]
    fn keeps_flags_drops_prompts() {
        let args: Vec<String> = ["/x/claude", "claude", "--model", "opus", "fix the bug", "--resume", "abc", "--dangerously-skip-permissions"].iter().map(|s| s.to_string()).collect();
        let (cmd, _) = resume_cmd("claude", -1, &args, &[("CLAUDE_CONFIG_DIR".into(), "/tmp/no such".into())]);
        assert_eq!(cmd, "CLAUDE_CONFIG_DIR='/tmp/no such' claude '--model' 'opus' '--dangerously-skip-permissions' --continue");
    }
}
