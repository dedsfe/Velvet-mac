//! Talk instead of typing: ffmpeg records the default mic, a local whisper.cpp server
//! (model kept warm after the first use) turns it into text. Nothing leaves the Mac.

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const PORT: u16 = 18731;

pub enum State {
    Idle,
    Recording { child: Child, since: Instant, file: PathBuf },
}

pub struct Voice {
    pub state: State,
    server: Option<Child>,
    pub error: Option<(String, Instant)>,
    /// Recordings still being turned into text. The mic is free meanwhile.
    pub busy: usize,
    /// The pane that was in front when the current recording started: its text goes there.
    pub target: u64,
    count: u32,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// One file per recording, so a new one can start while the last is still transcribing.
fn wav(n: u32) -> PathBuf {
    let d = home().join("Library/Caches/Velvet");
    let _ = std::fs::create_dir_all(&d);
    d.join(format!("voice-{n}.wav"))
}

fn bin(name: &str) -> Option<PathBuf> {
    ["/opt/homebrew/bin", "/usr/local/bin"].iter().map(|d| PathBuf::from(d).join(name)).find(|p| p.exists())
}

/// The best ggml model on disk (turbo first), or `VELVET_WHISPER_MODEL`.
fn model() -> Option<PathBuf> {
    if let Ok(m) = std::env::var("VELVET_WHISPER_MODEL") {
        return Some(m.into());
    }
    let h = home();
    let dirs = [h.join(".tars/modelos"), h.join(".cache/whisper"), h.join("models"), h.join(".local/share/whisper"), "/opt/homebrew/share/whisper-cpp".into()];
    let mut found: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("ggml-") && n.to_string_lossy().ends_with(".bin")))
        .collect();
    let rank = |p: &PathBuf| {
        let n = p.to_string_lossy();
        if n.contains("turbo") { 0 } else if n.contains("small") { 1 } else if n.contains("medium") { 2 } else if n.contains("base") { 3 } else { 4 }
    };
    found.sort_by_key(rank);
    found.into_iter().next()
}

fn server_up() -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_millis(150)).is_ok()
}

impl Voice {
    pub fn new() -> Self {
        // A server left behind by a previous run would hold the port.
        let _ = Command::new("pkill").args(["-f", &format!("whisper-server.*--port {PORT}")]).status();
        Self { state: State::Idle, server: None, error: None, busy: 0, target: 0, count: 0 }
    }

    pub fn fail(&mut self, msg: impl Into<String>) {
        self.error = Some((msg.into(), Instant::now()));
    }

    /// Loads the model in the background while you talk.
    fn warm(&mut self) {
        if self.server.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none()) || server_up() {
            return;
        }
        let (Some(srv), Some(m)) = (bin("whisper-server"), model()) else { return };
        self.server = Command::new(srv)
            .args(["-m", &m.to_string_lossy(), "-l", "pt", "--port", &PORT.to_string(), "-t", "4"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
    }

    pub fn start(&mut self, target: u64) {
        if !matches!(self.state, State::Idle) {
            return;
        }
        self.target = target;
        self.count += 1;
        let file = wav(self.count);
        let Some(ff) = bin("ffmpeg") else { return self.fail("ffmpeg não encontrado (brew install ffmpeg)") };
        if model().is_none() {
            return self.fail("Nenhum modelo do Whisper encontrado");
        }
        self.warm();
        // Test hook: pretend to record, then hand over this file.
        if std::env::var("VELVET_VOICE_FILE").is_ok() {
            if let Ok(child) = Command::new("/bin/sleep").arg("600").spawn() {
                self.state = State::Recording { child, since: Instant::now(), file };
            }
            return;
        }
        let _ = std::fs::remove_file(&file);
        match Command::new(ff)
            .args(["-loglevel", "error", "-f", "avfoundation", "-i", ":default", "-ac", "1", "-ar", "16000", "-y"])
            .arg(&file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                self.error = None;
                self.state = State::Recording { child, since: Instant::now(), file };
            }
            Err(_) => self.fail("Não consegui abrir o microfone"),
        }
    }

    /// Stops the mic; returns the file to transcribe (None if it died, e.g. no permission).
    pub fn stop(&mut self) -> Option<PathBuf> {
        let State::Recording { mut child, since, file } = std::mem::replace(&mut self.state, State::Idle) else { return None };
        // SIGINT lets ffmpeg finish the WAV header.
        let _ = Command::new("kill").args(["-INT", &child.id().to_string()]).status();
        let t = Instant::now();
        while child.try_wait().ok().flatten().is_none() && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        if let Ok(f) = std::env::var("VELVET_VOICE_FILE") {
            self.busy += 1;
            return Some(f.into());
        }
        let ok = std::fs::metadata(&file).map(|m| m.len() > 4000).unwrap_or(false);
        if !ok {
            self.fail(if since.elapsed() < Duration::from_millis(600) { "Muito curto, segura mais um pouco" } else { "Sem áudio: libera o microfone pro Velvet em Ajustes › Privacidade" });
            return None;
        }
        self.busy += 1;
        Some(file)
    }

    /// Throws the recording away.
    pub fn cancel(&mut self) {
        if let State::Recording { mut child, file, .. } = std::mem::replace(&mut self.state, State::Idle) {
            let _ = child.kill();
            let _ = std::fs::remove_file(file);
        }
    }

    pub fn shutdown(&mut self) {
        if let State::Recording { child, .. } = &mut self.state {
            let _ = child.kill();
        }
        if let Some(s) = self.server.as_mut() {
            let _ = s.kill();
        }
    }
}

/// Runs on a background thread: server if it comes up, whisper-cli otherwise.
pub fn transcribe(file: PathBuf) -> Result<String, String> {
    let t = Instant::now();
    while !server_up() && t.elapsed() < Duration::from_secs(40) {
        std::thread::sleep(Duration::from_millis(150));
    }
    let out = if server_up() {
        Command::new("/usr/bin/curl")
            .args(["-s", "--max-time", "60", &format!("http://127.0.0.1:{PORT}/inference"), "-F"])
            .arg(format!("file=@{}", file.to_string_lossy()))
            .args(["-F", "response_format=text", "-F", "language=pt", "-F", "temperature=0"])
            .output()
    } else {
        let (Some(cli), Some(m)) = (bin("whisper-cli"), model()) else { return Err("Whisper não está instalado".into()) };
        Command::new(cli).args(["-m", &m.to_string_lossy(), "-l", "pt", "-nt", "-np", "-f"]).arg(&file).output()
    };
    if std::env::var("VELVET_VOICE_FILE").is_err() {
        let _ = std::fs::remove_file(&file);
    }
    let out = out.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let text = clean(&text);
    if text.is_empty() { Err("Não entendi nada, tenta de novo".into()) } else { Ok(text) }
}

/// One line, no whisper filler like "[Música]" or "Legendas pela comunidade…".
fn clean(raw: &str) -> String {
    let mut s = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    while let (Some(a), Some(b)) = (s.find(['[', '(']), s.find([']', ')'])) {
        if b <= a {
            break;
        }
        s.replace_range(a..=b, "");
    }
    let s = s.trim().to_string();
    let lower = s.to_lowercase();
    if lower.contains("legendas pela comunidade") || lower.contains("amara.org") || lower == "obrigado." || lower == "tchau." {
        return String::new();
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
