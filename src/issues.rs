//! Problems you noted with the dock's bug button: one JSON list in ~/.config/velvet/issues.json
//! (and `velvet issues` reads it, so an agent can go fix them).

use std::path::PathBuf;

#[derive(Clone)]
pub struct Issue {
    /// When (unix seconds).
    pub at: u64,
    pub text: String,
    /// Where you were: canvas or grid, the pane in front.
    pub place: String,
    pub done: bool,
}

fn path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/issues.json")
}

pub fn load() -> Vec<Issue> {
    let v: serde_json::Value = std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            Some(Issue {
                at: e["at"].as_u64().unwrap_or(0),
                text: e["text"].as_str()?.to_string(),
                place: e["place"].as_str().unwrap_or("").to_string(),
                done: e["done"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

pub fn save(all: &[Issue]) {
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let v: Vec<serde_json::Value> = all.iter().map(|i| serde_json::json!({ "at": i.at, "text": i.text, "place": i.place, "done": i.done })).collect();
    if let Ok(s) = serde_json::to_string_pretty(&v) {
        let _ = std::fs::write(p, s);
    }
}

pub fn open_count() -> usize {
    load().iter().filter(|i| !i.done).count()
}

pub fn ago(t: u64) -> String {
    let d = crate::team::now_secs().saturating_sub(t);
    match d {
        0..=59 => "agora".into(),
        60..=3599 => format!("há {} min", d / 60),
        3600..=86399 => format!("há {} h", d / 3600),
        _ => format!("há {} d", d / 86400),
    }
}

/// `velvet issues`: the open ones (and `--all` the fixed ones too), numbered.
pub fn text(all_too: bool) -> String {
    let all = load();
    let mut out = String::new();
    for (i, it) in all.iter().enumerate() {
        if it.done && !all_too {
            continue;
        }
        out += &format!("{} {}{} — {} ({})\n", i + 1, if it.done { "[feito] " } else { "" }, it.text, ago(it.at), it.place);
    }
    if out.is_empty() {
        out = "no open issues\n".into();
    }
    out
}
