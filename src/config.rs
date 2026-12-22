//! ~/.config/velvet/config — tiny `key = value` file, written by the settings menu.

use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    /// How many messages the pane's copy button takes from a Claude conversation.
    pub copy_messages: usize,
    /// Mic: true = hold to talk (push-to-talk), false = click to start / click to stop.
    pub mic_hold: bool,
    /// Ring + bounce the Dock when a background terminal finishes or rings.
    pub notify: bool,
    /// Sound when an agent finishes, and when a terminal rings for you ("None" = silent).
    pub sound_done: String,
    pub sound_ask: String,
    /// Serve the phone remote on the local network (and Tailscale).
    pub remote: bool,
    /// Away from home: Cloudflare tunnel + Mac kept awake.
    pub tunnel: bool,
    /// WhatsApp chats pinned to the throw shelf: (chat id, name).
    pub favorites: Vec<(String, String)>,
    /// Terminal text size, in points.
    pub font_size: f32,
    /// Arc-style: the list of terminals as tabs across the top instead of the sidebar.
    pub tabs_top: bool,
    /// What sits behind the terminals: "black", "glass", "white" or "photo".
    pub backdrop: String,
    /// The picture for the "photo" background.
    pub photo: String,
    /// What the dock at the bottom shows: the bug button, the mic, the agents (+).
    pub dock_bug: bool,
    pub dock_mic: bool,
    pub dock_agents: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { copy_messages: 10, mic_hold: false, notify: true, sound_done: "Glass".into(), sound_ask: "Pop".into(), remote: false, tunnel: false, favorites: vec![], font_size: 13.0, tabs_top: false, backdrop: "black".into(), photo: String::new(), dock_bug: true, dock_mic: true, dock_agents: true }
    }
}

fn path() -> PathBuf {
    if let Ok(p) = std::env::var("VELVET_CONFIG") {
        return PathBuf::from(p);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/config")
}

impl Config {
    pub fn load() -> Self {
        let mut c = Self::default();
        let text = std::fs::read_to_string(path()).unwrap_or_default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim().trim_matches('"');
            match k.trim() {
                "copy_messages" => c.copy_messages = v.parse().unwrap_or(c.copy_messages).clamp(1, 200),
                "mic_mode" => c.mic_hold = v == "hold",
                "notify" => c.notify = v != "false",
                "sound_done" => c.sound_done = v.to_string(),
                "sound_ask" => c.sound_ask = v.to_string(),
                "remote" => c.remote = v == "true",
                "tunnel" => c.tunnel = v == "true",
                "font_size" => c.font_size = v.parse().unwrap_or(c.font_size).clamp(9.0, 24.0),
                "tabs" => c.tabs_top = v == "top",
                "backdrop" => c.backdrop = v.to_string(),
                "photo" => c.photo = v.to_string(),
                "dock_hide" => {
                    let h: Vec<&str> = v.split(',').map(str::trim).collect();
                    c.dock_bug = !h.contains(&"bug");
                    c.dock_mic = !h.contains(&"mic");
                    c.dock_agents = !h.contains(&"agents");
                }
                "whatsapp" => {
                    c.favorites = v.split(";;").filter_map(|f| f.split_once('|')).map(|(id, n)| (id.to_string(), n.to_string())).filter(|f| !f.0.is_empty()).collect();
                }
                _ => {}
            }
        }
        c
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let body = format!(
            "# Velvet settings (the ⚙ menu writes this file)\ncopy_messages = {}\nmic_mode = \"{}\"\nnotify = {}\nsound_done = \"{}\"\nsound_ask = \"{}\"\nremote = {}\ntunnel = {}\nfont_size = {}\ntabs = \"{}\"\nbackdrop = \"{}\"\nphoto = \"{}\"\ndock_hide = \"{}\"\nwhatsapp = \"{}\"\n",
            self.copy_messages,
            if self.mic_hold { "hold" } else { "toggle" },
            self.notify,
            self.sound_done,
            self.sound_ask,
            self.remote,
            self.tunnel,
            self.font_size,
            if self.tabs_top { "top" } else { "side" },
            self.backdrop,
            self.photo.replace('"', ""),
            [("bug", self.dock_bug), ("mic", self.dock_mic), ("agents", self.dock_agents)].iter().filter(|x| !x.1).map(|x| x.0).collect::<Vec<_>>().join(","),
            self.favorites.iter().map(|(id, n)| format!("{}|{}", id, n.replace([';', '|', '"', '\n'], " "))).collect::<Vec<_>>().join(";;")
        );
        let _ = std::fs::write(p, body);
    }
}
