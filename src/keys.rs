//! Keyboard shortcuts you can change: Settings › Keyboard shortcuts, click one,
//! press the new keys. Kept in ~/.config/velvet/keys as `id = cmd+shift+d`.

use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

pub struct Bind {
    pub id: &'static str,
    pub label: &'static str,
    pub default: &'static str,
}

const fn b(id: &'static str, label: &'static str, default: &'static str) -> Bind {
    Bind { id, label, default }
}

pub const BINDS: [Bind; 22] = [
    b("new_terminal", "New terminal", "cmd+t"),
    b("new_workspace", "New workspace", "cmd+n"),
    b("split_right", "Split right", "cmd+d"),
    b("split_down", "Split down", "cmd+shift+d"),
    b("close", "Close terminal", "cmd+w"),
    b("next", "Next terminal", "cmd+]"),
    b("prev", "Previous terminal", "cmd+["),
    b("zoom", "Zoom pane", "cmd+shift+enter"),
    b("focus_only", "Focus: hide the other panes", "cmd+shift+m"),
    b("canvas", "Canvas (endless board)", "cmd+shift+k"),
    b("grid", "Arrange in a grid", "cmd+shift+g"),
    b("sidebar", "Show / hide sidebar", "cmd+b"),
    b("palette", "Command palette", "cmd+p"),
    b("settings", "Settings", "cmd+,"),
    b("voice", "Microphone", "cmd+shift+space"),
    b("attach", "Attach image", "cmd+shift+i"),
    b("browser", "Browser", "cmd+shift+b"),
    b("browser_mode", "Browser mode", "cmd+shift+f"),
    b("editor", "Editor", "cmd+shift+e"),
    b("hosts", "Remote hosts", "cmd+shift+r"),
    b("font_bigger", "Bigger text", "cmd+="),
    b("font_smaller", "Smaller text", "cmd+-"),
];

fn path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/keys")
}

fn load() -> Vec<String> {
    let mut v: Vec<String> = BINDS.iter().map(|b| b.default.to_string()).collect();
    for line in std::fs::read_to_string(path()).unwrap_or_default().lines() {
        let Some((k, c)) = line.split_once('=') else { continue };
        if let Some(i) = index(k.trim()) {
            v[i] = c.trim().to_string();
        }
    }
    v
}

fn map() -> &'static Mutex<Vec<String>> {
    static MAP: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(load()))
}

fn save(v: &[String]) {
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut body = String::from("# Velvet shortcuts (Settings › Keyboard shortcuts writes this file). Empty = no shortcut.\n");
    for (b, c) in BINDS.iter().zip(v) {
        body.push_str(&format!("{} = {}\n", b.id, c));
    }
    let _ = std::fs::write(p, body);
}

pub fn index(id: &str) -> Option<usize> {
    BINDS.iter().position(|b| b.id == id)
}

/// The combo bound to a command right now ("" when it has none).
pub fn combo(i: usize) -> String {
    map().lock().unwrap().get(i).cloned().unwrap_or_default()
}

/// Which command these keys trigger.
pub fn lookup(combo: &str) -> Option<usize> {
    map().lock().unwrap().iter().position(|c| !c.is_empty() && c == combo)
}

/// Binds; whoever had these keys before loses them (one combo, one command).
pub fn set(i: usize, combo: &str) {
    let mut m = map().lock().unwrap();
    for c in m.iter_mut() {
        if c == combo {
            c.clear();
        }
    }
    m[i] = combo.to_string();
    save(&m);
}

pub fn reset(i: usize) {
    set(i, BINDS[i].default);
}

pub fn reset_all() {
    let mut m = map().lock().unwrap();
    *m = BINDS.iter().map(|b| b.default.to_string()).collect();
    save(&m);
}

/// A keystroke as text, modifiers always in the same order. None while only
/// modifiers are down, or with no ⌘/⌃/⌥ at all (that's just typing).
pub fn of(ks: &gpui::Keystroke) -> Option<String> {
    let m = ks.modifiers;
    if ks.key.is_empty() || matches!(ks.key.as_str(), "shift" | "control" | "alt" | "platform" | "cmd" | "function" | "fn") {
        return None;
    }
    if !(m.platform || m.control || m.alt) {
        return None;
    }
    let mut s = String::new();
    for (on, name) in [(m.control, "ctrl+"), (m.alt, "alt+"), (m.platform, "cmd+"), (m.shift, "shift+")] {
        if on {
            s.push_str(name);
        }
    }
    s.push_str(&ks.key);
    Some(s)
}

/// The key itself, without modifiers ("space" of "cmd+shift+space").
pub fn key_of(combo: &str) -> &str {
    if combo.ends_with('+') { "+" } else { combo.rsplit('+').next().unwrap_or("") }
}

/// "cmd+shift+d" → "⇧⌘D", the way macOS menus write it.
pub fn pretty(combo: &str) -> String {
    if combo.is_empty() {
        return "—".into();
    }
    let key = key_of(combo);
    let mods = &combo[..combo.len() - key.len()];
    let mut s = String::new();
    for (name, sym) in [("ctrl+", "⌃"), ("alt+", "⌥"), ("shift+", "⇧"), ("cmd+", "⌘")] {
        if mods.contains(name) {
            s.push_str(sym);
        }
    }
    s.push_str(&match key {
        "space" => "Space".to_string(),
        "enter" => "↩".to_string(),
        "escape" => "Esc".to_string(),
        "backspace" => "⌫".to_string(),
        "delete" => "⌦".to_string(),
        "tab" => "⇥".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        k => k.to_uppercase(),
    });
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_combos_like_macos() {
        assert_eq!(pretty("cmd+shift+d"), "⇧⌘D");
        assert_eq!(pretty("ctrl+alt+cmd+space"), "⌃⌥⌘Space");
        assert_eq!(pretty("cmd++"), "⌘+");
        assert_eq!(pretty(""), "—");
        assert_eq!(key_of("cmd+shift+space"), "space");
    }
}
