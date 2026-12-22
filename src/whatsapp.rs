//! WhatsApp through LocalWhatsAppMCP (the app on this Mac that holds the WhatsApp
//! session). Velvet pairs once with a single-use code from that app, then speaks
//! MCP over its localhost port: find chats, send attachments. Everything blocking
//! here runs on a background thread.

use std::{
    io::{Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    time::Duration,
};

const HOST: &str = "127.0.0.1:32191";

fn token_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/whatsapp-token")
}

/// Velvet's own token, else the one LocalWhatsAppMCP already gave this Mac (pairing.json):
/// paired once there, Velvet shouldn't ask for a code again.
pub fn saved_token() -> Option<String> {
    let own = std::fs::read_to_string(token_path()).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    // After Disconnect, Velvet stops borrowing LocalWhatsAppMCP's login too.
    let borrow = !PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/whatsapp-no-borrow").is_file();
    own.or_else(|| {
        if !borrow {
            return None;
        }
        let p = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/local-whatsapp-mcp/pairing.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
        v["access_token"].as_str().map(str::to_string).filter(|t| !t.is_empty())
    })
}

pub fn forget() {
    let _ = std::fs::remove_file(token_path());
    let _ = std::fs::write(PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/whatsapp-no-borrow"), "");
    if let Some(w) = wacli() {
        let _ = std::process::Command::new(w).args(["--store", &store().to_string_lossy(), "auth", "logout"]).output();
    }
    let _ = std::fs::remove_file(store().join(".paired"));
}

// ---------- built in: wacli (MIT, github.com/steipete/wacli) ----------
//
// Velvet ships wacli next to itself and links as a WhatsApp device of its own: the
// person scans a QR code in Settings, like WhatsApp Web. No other app needed.

fn store() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/whatsapp")
}

/// The wacli binary: inside Velvet.app (Contents/Helpers), else a local build.
pub fn wacli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut tries = vec![];
    if let Some(mac) = exe.parent() {
        tries.push(mac.join("../Helpers/wacli"));
        tries.push(mac.join("wacli"));
    }
    tries.push(PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Programação/vendor/wacli/dist/wacli"));
    tries.into_iter().find(|p| p.is_file())
}

/// Linked through the built-in wacli (we leave a marker after a good pairing).
pub fn wacli_paired() -> bool {
    wacli().is_some() && store().join(".paired").is_file()
}

/// Velvet can send: its own link, or LocalWhatsAppMCP's.
pub fn paired() -> bool {
    wacli_paired() || saved_token().is_some()
}

fn wa(args: &[&str]) -> Result<serde_json::Value, String> {
    let w = wacli().ok_or("WhatsApp helper missing")?;
    let st = store();
    let _ = std::fs::create_dir_all(&st);
    let o = std::process::Command::new(w)
        .args(["--store", &st.to_string_lossy(), "--json", "--lock-wait", "20s"])
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("WhatsApp error").trim().trim_start_matches("Error:").trim().to_string();
        return Err(line);
    }
    Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)))
}

/// What the pairing screen shows while it runs.
#[derive(Clone, Default)]
pub struct Link {
    /// The QR payload to draw (it rotates every ~20 s).
    pub qr: Option<String>,
    pub done: bool,
    pub error: Option<String>,
}

/// Starts linking: runs `wacli auth` and keeps `state` up to date from its events.
pub fn link(state: std::sync::Arc<std::sync::Mutex<Link>>) {
    std::thread::spawn(move || {
        let set = |f: &dyn Fn(&mut Link)| {
            if let Ok(mut l) = state.lock() {
                f(&mut l)
            }
        };
        let Some(w) = wacli() else {
            set(&|l| l.error = Some("WhatsApp helper missing".into()));
            return;
        };
        let st = store();
        let _ = std::fs::create_dir_all(&st);
        let child = std::process::Command::new(w)
            .args(["--store", &st.to_string_lossy(), "--events", "auth", "--idle-exit", "15s", "--history-days", "1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                let m = e.to_string();
                set(&|l| l.error = Some(m.clone()));
                return;
            }
        };
        let mut last_err = String::new();
        if let Some(err) = child.stderr.take() {
            use std::io::BufRead;
            for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                    if !line.trim().is_empty() {
                        last_err = line.trim().to_string();
                    }
                    continue;
                };
                match v["event"].as_str().unwrap_or("") {
                    "qr_code" => {
                        let code = v["data"]["code"].as_str().unwrap_or("").to_string();
                        set(&|l| l.qr = Some(code.clone()));
                    }
                    // Scanned: the phone linked us. The rest is the first sync.
                    "connected" => {
                        let _ = std::fs::write(st.join(".paired"), "");
                        set(&|l| {
                            l.done = true;
                            l.qr = None;
                        });
                    }
                    "error" => last_err = v["data"]["message"].as_str().or(v["data"]["error"].as_str()).unwrap_or("WhatsApp error").to_string(),
                    _ => {}
                }
            }
        }
        let ok = child.wait().is_ok_and(|s| s.success());
        if ok || st.join(".paired").is_file() {
            let _ = std::fs::write(st.join(".paired"), "");
            set(&|l| {
                l.done = true;
                l.qr = None;
            });
        } else {
            let m = if last_err.is_empty() { "Linking stopped. Try again".to_string() } else { last_err };
            set(&|l| l.error = Some(m.clone()));
        }
    });
}

/// Is the WhatsApp app (LocalWhatsAppMCP) running at all?
pub fn service_up() -> bool {
    TcpStream::connect_timeout(&HOST.parse().unwrap(), Duration::from_millis(150)).is_ok()
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn header(&self, k: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(k)).map(|h| h.1.as_str())
    }
}

fn http(path: &str, body: &str, headers: &[(&str, &str)]) -> Result<Reply, String> {
    let mut s = TcpStream::connect_timeout(&HOST.parse().unwrap(), Duration::from_secs(2)).map_err(|_| "Open the LocalWhatsAppMCP app".to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(60))).ok();
    let mut req = format!("POST {path} HTTP/1.1\r\nHost: {HOST}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).map_err(|e| e.to_string())?;
    let mut raw = vec![];
    s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("bad reply")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut rest = raw[split + 4..].to_vec();
    let mut lines = head.lines();
    let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect();
    if headers.iter().any(|h| h.0.eq_ignore_ascii_case("transfer-encoding") && h.1.contains("chunked")) {
        rest = dechunk(&rest);
    }
    Ok(Reply { status, headers, body: String::from_utf8_lossy(&rest).to_string() })
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[..i]).split(';').next().unwrap_or("0").trim(), 16).unwrap_or(0);
        b = &b[i + 2..];
        if size == 0 || b.len() < size {
            break;
        }
        out.extend_from_slice(&b[..size]);
        b = &b[(size + 2).min(b.len())..];
    }
    out
}

/// A JSON-RPC reply, whether it came back as plain JSON or as an SSE stream.
fn rpc_result(r: &Reply) -> Result<serde_json::Value, String> {
    let text = if r.header("content-type").is_some_and(|c| c.contains("event-stream")) {
        r.body.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim).filter(|l| l.contains("\"id\"")).last().unwrap_or("").to_string()
    } else {
        r.body.clone()
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| format!("WhatsApp app replied {}", r.status))?;
    if let Some(e) = v.get("error") {
        return Err(e["message"].as_str().unwrap_or("WhatsApp error").to_string());
    }
    Ok(v["result"].clone())
}

/// Is this clipboard text the pairing sentence (or bare code) LocalWhatsAppMCP copies?
pub fn looks_like_code(text: &str) -> bool {
    let t = text.trim();
    if t.contains("/pairing/redeem") {
        return true;
    }
    // A bare code: one long token, no spaces.
    t.len() >= 16 && t.len() <= 200 && !t.contains(char::is_whitespace) && !t.contains('/') && !t.contains("DEMO") && !t.contains("PREVIEW")
}

/// Trades the app's single-use pairing code for Velvet's own access token.
pub fn pair(code: &str) -> Result<(), String> {
    let code = code.trim();
    // People paste the whole sentence the app shows; the code is its longest word.
    let code = code
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',' || c == '{' || c == '}' || c == ':')
        .max_by_key(|w| w.len())
        .unwrap_or(code);
    let r = http("/pairing/redeem", &serde_json::json!({ "token": code }).to_string(), &[])?;
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap_or_default();
    let token = v["access_token"].as_str().or_else(|| v["token"].as_str()).ok_or("That code didn't work. Make a new one in LocalWhatsAppMCP")?;
    let p = token_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(&p, token).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/whatsapp-no-borrow"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

struct Session {
    token: String,
    id: Option<String>,
}

impl Session {
    fn open() -> Result<Self, String> {
        let token = saved_token().ok_or("Connect WhatsApp in Settings first")?;
        let mut s = Session { token, id: None };
        let init = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "Velvet", "version": "0.1" } }
        });
        let r = s.post(&init.to_string())?;
        if r.status == 401 {
            return Err("WhatsApp disconnected Velvet: pair again".into());
        }
        s.id = r.header("mcp-session-id").map(str::to_string);
        rpc_result(&r)?;
        let _ = s.post(&serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string());
        Ok(s)
    }

    fn post(&self, body: &str) -> Result<Reply, String> {
        let bearer = format!("Bearer {}", self.token);
        let mut h = vec![("Authorization", bearer.as_str())];
        if let Some(id) = &self.id {
            h.push(("Mcp-Session-Id", id));
        }
        http("/mcp", body, &h)
    }

    fn call(&self, tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let body = serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": tool, "arguments": args } });
        let res = rpc_result(&self.post(&body.to_string())?)?;
        let text = res["content"].as_array().and_then(|c| c.iter().find_map(|i| i["text"].as_str())).unwrap_or("").to_string();
        if res["isError"] == true {
            return Err(if text.is_empty() { "WhatsApp refused".into() } else { text });
        }
        // Prefer structured output; fall back to JSON inside the text block.
        if !res["structuredContent"].is_null() {
            return Ok(res["structuredContent"].clone());
        }
        Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub id: String,
    pub name: String,
}

/// Walks whatever shape the tool returns and keeps anything that looks like a chat.
fn collect_chats(v: &serde_json::Value, out: &mut Vec<Chat>) {
    match v {
        serde_json::Value::Array(a) => a.iter().for_each(|x| collect_chats(x, out)),
        serde_json::Value::Object(o) => {
            let id = ["chat_id", "chat_jid", "id", "jid"].iter().find_map(|k| o.get(*k).and_then(|x| x.as_str()));
            let name = ["name", "display_name", "title", "push_name", "chat_name"].iter().find_map(|k| o.get(*k).and_then(|x| x.as_str()));
            match (id, name) {
                (Some(id), Some(name)) if !name.is_empty() => {
                    if !out.iter().any(|c| c.id == id) {
                        out.push(Chat { id: id.to_string(), name: name.to_string() });
                    }
                }
                _ => o.values().for_each(|x| collect_chats(x, out)),
            }
        }
        _ => {}
    }
}

/// Lowercase without accents, for matching what's typed against chat names.
fn fold(s: &str) -> String {
    s.to_lowercase().chars().map(|c| match c {
        'á' | 'à' | 'ã' | 'â' | 'ä' => 'a',
        'é' | 'ê' | 'è' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'õ' | 'ô' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        c => c,
    }).collect()
}

/// WhatsApp's own search wants the accents ("mae" misses "Mãe"), so what's typed is also
/// tried with one accented letter at a time: "mae" → "mãe", "máe", "maé"…
fn spellings(q: &str) -> Vec<String> {
    let base: Vec<char> = q.chars().collect();
    let mut out = vec![q.to_string()];
    for (i, c) in base.iter().enumerate() {
        let alts: &[char] = match c.to_ascii_lowercase() {
            'a' => &['ã', 'á', 'â'],
            'e' => &['é', 'ê'],
            'i' => &['í'],
            'o' => &['ó', 'õ', 'ô'],
            'u' => &['ú'],
            'c' => &['ç'],
            _ => &[],
        };
        for a in alts {
            let mut v = base.clone();
            v[i] = *a;
            out.push(v.into_iter().collect());
        }
    }
    out.truncate(14);
    out
}

/// Chats whose name has what's typed in it, accents or not; the closest first.
pub fn find_chats(query: &str) -> Result<Vec<Chat>, String> {
    let mut out: Vec<Chat> = vec![];
    let mut first_err = None;
    let mut add = |v: Result<serde_json::Value, String>, out: &mut Vec<Chat>| match v {
        Ok(v) => {
            let mut got = vec![];
            collect_chats(&v, &mut got);
            for c in got {
                if !out.iter().any(|o| o.id == c.id) {
                    out.push(c);
                }
            }
        }
        Err(e) => {
            first_err.get_or_insert(e);
        }
    };
    if wacli_paired() {
        for q in spellings(query) {
            add(wa(&["chats", "list", "--query", &q, "--limit", "8"]), &mut out);
        }
    } else {
        let s = Session::open()?;
        for q in spellings(query) {
            add(s.call("find_conversations", serde_json::json!({ "query": q, "limit": 8 })), &mut out);
        }
    }
    if out.is_empty() {
        if let Some(e) = first_err {
            return Err(e);
        }
    }
    let q = fold(query.trim());
    out.retain(|c| fold(&c.name).contains(&q));
    // "Mãe" before "Aniversário Maestro": the name that starts with it, then the shorter one.
    out.sort_by_key(|c| {
        let n = fold(&c.name);
        (!n.starts_with(&q), !n.split_whitespace().any(|w| w.starts_with(&q)), n.len())
    });
    out.truncate(8);
    Ok(out)
}

fn mime(p: &Path) -> &'static str {
    match p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("pdf") => "application/pdf",
        Some("zip") => "application/zip",
        Some("txt" | "md" | "log") => "text/plain",
        _ => "application/octet-stream",
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Sends a text message to the chat.
pub fn send_text(chat: &str, text: &str) -> Result<(), String> {
    if wacli_paired() {
        wa(&["send", "text", "--to", chat, "--message", text])?;
        return Ok(());
    }
    let s = Session::open()?;
    let mut id = [0u8; 8];
    if let Ok(mut r) = std::fs::File::open("/dev/urandom") {
        let _ = r.read_exact(&mut id);
    }
    let request_id = format!("velvet-{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>());
    s.call("send_text", serde_json::json!({ "chat_id": chat, "request_id": request_id, "text": text }))?;
    Ok(())
}

/// Sends each file to the chat. Stops at the first refusal and says why.
pub fn send_files(chat: &str, files: &[PathBuf]) -> Result<(), String> {
    if wacli_paired() {
        for f in files {
            if f.is_dir() {
                return Err("Folders can't be sent, only files".into());
            }
            wa(&["send", "file", "--to", chat, "--file", &f.to_string_lossy()])?;
        }
        return Ok(());
    }
    let s = Session::open()?;
    for f in files {
        if f.is_dir() {
            return Err("Folders can't be sent, only files".into());
        }
        let data = std::fs::read(f).map_err(|e| format!("Can't read {}: {e}", f.display()))?;
        if data.len() > 60 * 1024 * 1024 {
            return Err("That file is over 60 MB".into());
        }
        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        let mut id = [0u8; 8];
        if let Ok(mut r) = std::fs::File::open("/dev/urandom") {
            let _ = r.read_exact(&mut id);
        }
        let request_id = format!("velvet-{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>());
        s.call(
            "send_attachment",
            serde_json::json!({ "chat_id": chat, "request_id": request_id, "data_base64": base64(&data), "filename": name, "mime_type": mime(f) }),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_reference() {
        assert_eq!(super::base64(b"Velvet!"), "VmVsdmV0IQ==");
        assert_eq!(super::base64(b"ab"), "YWI=");
        assert_eq!(super::base64(b"abc"), "YWJj");
    }

    #[test]
    fn dechunks() {
        assert_eq!(super::dechunk(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), b"Wikipedia");
    }
}
