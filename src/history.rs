//! What you've visited, for the address bar's autocomplete. Starts from your Chrome and
//! Safari history (read once), then learns from the pages opened in Velvet.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone)]
struct Entry {
    url: String,
    visits: u64,
}

static LIST: Mutex<Option<Vec<Entry>>> = Mutex::new(None);
/// The last address each browser pane was seen on (so a page counts once per visit).
static SEEN: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);

fn file() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/history.json")
}

/// "https://www.x.com/home" → "x.com/home".
pub fn bare(url: &str) -> &str {
    let u = url.trim();
    let u = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(u);
    let u = u.strip_prefix("www.").unwrap_or(u);
    u.trim_end_matches('/')
}

fn import() -> Vec<Entry> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut map: HashMap<String, u64> = HashMap::new();
    let chromes = ["Google/Chrome", "Arc/User Data", "BraveSoftware/Brave-Browser", "Microsoft Edge"];
    for c in chromes {
        let db = home.join("Library/Application Support").join(c).join("Default/History");
        if db.exists() {
            if let Ok(rows) = crate::cookies::sqlite_json(&db, "SELECT url, visit_count AS n FROM urls WHERE visit_count > 0 ORDER BY visit_count DESC LIMIT 4000") {
                for r in rows {
                    if let (Some(u), Some(n)) = (r["url"].as_str(), r["n"].as_u64()) {
                        *map.entry(u.to_string()).or_default() += n;
                    }
                }
            }
        }
    }
    let safari = home.join("Library/Safari/History.db");
    if safari.exists() {
        if let Ok(rows) = crate::cookies::sqlite_json(&safari, "SELECT url, visit_count AS n FROM history_items ORDER BY visit_count DESC LIMIT 4000") {
            for r in rows {
                if let (Some(u), Some(n)) = (r["url"].as_str(), r["n"].as_u64()) {
                    *map.entry(u.to_string()).or_default() += n;
                }
            }
        }
    }
    map.into_iter().filter(|(u, _)| u.starts_with("http")).map(|(url, visits)| Entry { url, visits }).collect()
}

fn with<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    let mut g = LIST.lock().unwrap();
    if g.is_none() {
        let loaded: Option<Vec<Entry>> = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).map(|v| {
            v.as_array().into_iter().flatten().filter_map(|e| Some(Entry { url: e["u"].as_str()?.to_string(), visits: e["n"].as_u64().unwrap_or(1) })).collect()
        });
        *g = Some(match loaded {
            Some(l) => l,
            None => {
                let l = import();
                save(&l);
                l
            }
        });
    }
    f(g.as_mut().unwrap())
}

fn save(list: &[Entry]) {
    let v: Vec<serde_json::Value> = list.iter().map(|e| serde_json::json!({ "u": e.url, "n": e.visits })).collect();
    let _ = std::fs::create_dir_all(file().parent().unwrap());
    let _ = std::fs::write(file(), serde_json::Value::Array(v).to_string());
}

/// Warms it up off the main thread (the first import reads the browsers' databases).
pub fn preload() {
    std::thread::spawn(|| with(|_| ()));
}

/// Pane `id` is on `url` now: one more visit if it changed.
pub fn saw(id: u64, url: &str) {
    if !url.starts_with("http") {
        return;
    }
    {
        let mut s = SEEN.lock().unwrap();
        let m = s.get_or_insert_with(HashMap::new);
        if m.get(&id).is_some_and(|u| u == url) {
            return;
        }
        m.insert(id, url.to_string());
    }
    let url = url.to_string();
    std::thread::spawn(move || {
        with(|l| {
            match l.iter_mut().find(|e| e.url == url) {
                Some(e) => e.visits += 1,
                None => l.push(Entry { url, visits: 1 }),
            }
            save(l);
        })
    });
}

/// The rest of what you're typing, from what you visit most: "x" → ".com" (for x.com).
/// Sites first ("x.com"), then full addresses ("x.com/home").
pub fn complete(typed: &str) -> Option<String> {
    let t = typed.trim().to_lowercase();
    if t.is_empty() || t.contains(' ') {
        return None;
    }
    let Ok(g) = LIST.try_lock() else { return None };
    let list = g.as_ref()?;
    let mut hosts: HashMap<&str, u64> = HashMap::new();
    let mut best_full: Option<(&str, u64)> = None;
    for e in list {
        let b = bare(&e.url);
        let lb = b.to_lowercase();
        if !lb.starts_with(&t) {
            continue;
        }
        let host = b.split('/').next().unwrap_or(b);
        if host.len() >= t.len() && host.to_lowercase().starts_with(&t) {
            *hosts.entry(host).or_default() += e.visits;
        }
        if best_full.is_none_or(|(_, n)| e.visits > n) {
            best_full = Some((b, e.visits));
        }
    }
    let pick = if t.contains('/') { best_full.map(|b| b.0) } else { hosts.into_iter().max_by_key(|h| h.1).map(|h| h.0).or(best_full.map(|b| b.0)) }?;
    (pick.len() > t.len() && pick.is_char_boundary(t.len())).then(|| pick[t.len()..].to_string())
}
