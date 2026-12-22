//! Remote control: Velvet serves a small web app on your network, so the phone
//! can watch every pane and type into it. Plain std threads, no framework.
//!
//! Every request needs the pairing token (in the QR code). Off by default.
//! Outside your Wi-Fi, use Tailscale: Velvet shows the 100.x address too.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use crate::terminal::RemoteHandle;

pub const PORT: u16 = 7878;

/// Files sent from the Mac to the phone: the phone polls and offers to save them.
struct Sent {
    id: u64,
    name: String,
    path: PathBuf,
    at: std::time::Instant,
    /// Saved or skipped on the phone: off the card, but its link keeps working.
    seen: bool,
}

static INBOX: Mutex<Vec<Sent>> = Mutex::new(vec![]);
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Hands files to the phone. They wait 30 minutes; the last 12 are kept.
/// Where `velvet celular <arquivos>` (a separate process) leaves links for the running app.
pub fn outbox() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/celular")
}

/// `velvet celular a.mp4 b.mp4`: queues the files for the phone (the app picks them up
/// within a couple of seconds and offers them like a file thrown at the phone).
pub fn cli(args: &[String]) -> i32 {
    let dir = outbox();
    let _ = std::fs::create_dir_all(&dir);
    if args.is_empty() {
        eprintln!("uso: velvet celular <arquivo>...");
        return 1;
    }
    let mut code = 0;
    for a in args {
        let src = match std::fs::canonicalize(a) {
            Ok(p) if p.is_file() => p,
            _ => {
                eprintln!("não achei: {a}");
                code = 1;
                continue;
            }
        };
        let name = src.file_name().unwrap_or_default().to_os_string();
        let link = dir.join(&name);
        let _ = std::fs::remove_file(&link);
        if let Err(e) = std::os::unix::fs::symlink(&src, &link) {
            eprintln!("{a}: {e}");
            code = 1;
            continue;
        }
        println!("📱 {}", name.to_string_lossy());
    }
    if let Some((ip, _)) = addresses().iter().find(|a| !a.1).or(addresses().first()) {
        println!("No celular: abra o Velvet (http://{ip}:{PORT}) e salve os arquivos.");
    }
    code
}

/// Called by the app: files queued by `velvet celular` go to the phone. Cheap (a tiny dir).
pub fn take_outbox() -> usize {
    let dir = outbox();
    let mut paths = vec![];
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if let Ok(real) = std::fs::canonicalize(e.path()) {
            paths.push(real);
        }
        let _ = std::fs::remove_file(e.path());
    }
    if paths.is_empty() { 0 } else { offer(&paths) }
}

pub fn offer(paths: &[PathBuf]) -> usize {
    let Ok(mut inbox) = INBOX.lock() else { return 0 };
    inbox.retain(|s| s.at.elapsed() < Duration::from_secs(1800));
    let mut n = 0;
    for p in paths.iter().filter(|p| p.is_file()) {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        inbox.push(Sent { id: NEXT.fetch_add(1, Ordering::Relaxed), name, path: p.clone(), at: std::time::Instant::now(), seen: false });
        n += 1;
    }
    let len = inbox.len();
    if len > 12 {
        inbox.drain(..len - 12);
    }
    n
}

fn mime_of(name: &str) -> &'static str {
    match name.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("pdf") => "application/pdf",
        Some("txt" | "md" | "log") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Streams a file in chunks, honouring `Range`: iOS only plays (and saves) a video that way.
fn send_file(s: &mut TcpStream, path: &std::path::Path, name: &str, range: Option<(u64, Option<u64>)>, download: bool) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return respond(s, "404 Not Found", "text/plain", b"gone") };
    let total = f.metadata()?.len();
    let (start, end) = match range {
        Some((a, b)) if a < total => (a, b.unwrap_or(total - 1).min(total - 1)),
        Some(_) => {
            write!(s, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
            return Ok(());
        }
        None => (0, total.saturating_sub(1)),
    };
    let len = if total == 0 { 0 } else { end - start + 1 };
    write!(
        s,
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\n{}Content-Disposition: {}; filename=\"{}\"\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        if range.is_some() { "206 Partial Content" } else { "200 OK" },
        mime_of(name),
        if range.is_some() { format!("Content-Range: bytes {start}-{end}/{total}\r\n") } else { String::new() },
        if download { "attachment" } else { "inline" },
        name.replace('"', "")
    )?;
    f.seek(SeekFrom::Start(start))?;
    let mut left = len;
    let mut buf = vec![0u8; 256 * 1024];
    while left > 0 {
        let cap = left.min(buf.len() as u64) as usize;
        let n = f.read(&mut buf[..cap])?;
        if n == 0 {
            break;
        }
        s.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

#[derive(Clone)]
pub struct Pane {
    pub id: u64,
    pub title: String,
    pub agent: String,
    pub busy: bool,
    pub attention: bool,
    pub handle: RemoteHandle,
}

/// The app keeps this list current; the server only reads it.
pub type Registry = Arc<Mutex<Vec<Pane>>>;

pub struct Server {
    pub token: String,
    pub registry: Registry,
    stop: Arc<AtomicBool>,
}

fn token_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet/remote-token")
}

/// One token per Mac, kept across restarts so the phone stays paired.
fn load_token() -> String {
    if let Ok(t) = std::fs::read_to_string(token_path()) {
        let t = t.trim().to_string();
        if t.len() >= 20 {
            return t;
        }
    }
    let mut bytes = [0u8; 18];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut bytes);
    }
    let t: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let p = token_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&p, &t);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    t
}

/// Throws the old pairing away: every phone has to scan again.
pub fn reset_token() {
    let _ = std::fs::remove_file(token_path());
}

/// IPv4 addresses worth showing: Wi-Fi/Ethernet and Tailscale (100.64/10).
pub fn addresses() -> Vec<(String, bool)> {
    let mut out = vec![];
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                let o = ip.octets();
                let tailscale = o[0] == 100 && (64..128).contains(&o[1]);
                if !ip.is_loopback() && !ip.is_link_local() && (ip.is_private() || tailscale) {
                    let s = ip.to_string();
                    if !out.iter().any(|(a, _): &(String, bool)| a == &s) {
                        out.push((s, tailscale));
                    }
                }
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    // Tailscale first: it works from anywhere.
    out.sort_by_key(|a| !a.1);
    out
}

impl Server {
    pub fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", PORT))?;
        listener.set_nonblocking(true)?;
        let token = load_token();
        let registry: Registry = Arc::new(Mutex::new(vec![]));
        let stop = Arc::new(AtomicBool::new(false));
        let (t, r, s) = (token.clone(), registry.clone(), stop.clone());
        thread::Builder::new().name("velvet-remote".into()).spawn(move || {
            while !s.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (t, r) = (t.clone(), r.clone());
                        thread::spawn(move || {
                            let _ = handle(stream, &t, &r);
                        });
                    }
                    Err(_) => thread::sleep(Duration::from_millis(60)),
                }
            }
        })?;
        Ok(Self { token, registry, stop })
    }

    pub fn url(&self) -> Option<String> {
        addresses().first().map(|(ip, _)| format!("http://{ip}:{PORT}/#{}", self.token))
    }
}

/// Away from home: a Cloudflare quick tunnel to the phone server, and the Mac kept awake
/// (`caffeinate`) while it is on. No account, no prompt; the address changes each time it starts.
pub struct Tunnel {
    child: std::process::Child,
    awake: Option<std::process::Child>,
    url: Arc<Mutex<Option<String>>>,
}

fn cloudflared() -> Option<PathBuf> {
    ["/opt/homebrew/bin/cloudflared", "/usr/local/bin/cloudflared"].iter().map(PathBuf::from).find(|p| p.exists()).or_else(|| {
        std::env::var_os("PATH").and_then(|ps| std::env::split_paths(&ps).map(|d| d.join("cloudflared")).find(|p| p.exists()))
    })
}

/// Link fixo do celular (Worker em ~/.config/velvet/relay): guarda o endereço atual do túnel,
/// então o QR/favorito do celular não muda quando o túnel reinicia.
fn relay() -> Option<(String, String)> {
    let dir = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/velvet");
    let url = std::fs::read_to_string(dir.join("relay-url")).ok()?.trim().trim_end_matches('/').to_string();
    let secret = std::fs::read_to_string(dir.join("relay-secret")).ok()?.trim().to_string();
    (!url.is_empty() && !secret.is_empty()).then_some((url, secret))
}

/// Tells the relay where the tunnel is now ("" = offline). Blocking: call off the UI thread.
fn relay_set(to: &str) {
    if let Some((url, secret)) = relay() {
        let _ = std::process::Command::new("/usr/bin/curl")
            .args(["-s", "-m", "15", "--retry", "3", "-X", "POST", &format!("{url}/set"), "-H", &format!("x-relay-secret: {secret}"), "--data-binary", to])
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .status();
    }
}

/// The fixed phone address, when the relay is set up.
pub fn relay_url() -> Option<String> {
    relay().map(|(u, _)| u)
}

impl Tunnel {
    pub fn start() -> Result<Self, String> {
        use std::process::{Command, Stdio};
        let bin = cloudflared().ok_or("Install cloudflared (brew install cloudflared)")?;
        let mut child = Command::new(bin)
            .args(["tunnel", "--no-autoupdate", "--url", &format!("http://localhost:{PORT}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cloudflared: {e}"))?;
        let url = Arc::new(Mutex::new(None));
        if let Some(err) = child.stderr.take() {
            let u = url.clone();
            thread::Builder::new().name("velvet-tunnel".into()).spawn(move || {
                // cloudflared prints its address in the log; keep reading so its pipe never fills.
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if let Some(i) = line.find("https://") {
                        let a: String = line[i..].chars().take_while(|c| !c.is_whitespace() && *c != '|').collect();
                        if a.ends_with(".trycloudflare.com") {
                            relay_set(&a);
                            if let Ok(mut g) = u.lock() {
                                *g = Some(a);
                            }
                        }
                    }
                }
            }).ok();
        }
        // Dies with Velvet (-w), so a crash never leaves the Mac awake forever.
        let awake = Command::new("/usr/bin/caffeinate").args(["-dimsu", "-w", &std::process::id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
        Ok(Self { child, awake, url })
    }

    /// The public address, once cloudflared has it (a few seconds after start).
    pub fn url(&self) -> Option<String> {
        self.url.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        thread::spawn(|| relay_set(""));
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(a) = &mut self.awake {
            let _ = a.kill();
            let _ = a.wait();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn respond(s: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    s.write_all(body)
}

/// Same time whatever the input, so the token can't be guessed byte by byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn query<'a>(q: &'a str, key: &str) -> Option<&'a str> {
    q.split('&').find_map(|kv| kv.strip_prefix(key).and_then(|v| v.strip_prefix('=')))
}

fn handle(stream: TcpStream, token: &str, reg: &Registry) -> std::io::Result<()> {
    // macOS hands accepted sockets the listener's non-blocking flag. Without this, a request
    // that arrives in two packets (Safari on the iPhone does that, above all on 4G) dies with
    // WouldBlock and no answer, and a big answer gets cut in the middle.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut s = stream.try_clone()?;
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let mut len = 0usize;
    let mut auth = String::new();
    let mut have = String::new();
    let mut range: Option<(u64, Option<u64>)> = None;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        let lower = h.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0).min(256 * 1024);
        }
        if lower.starts_with("x-velvet-token:") {
            auth = h["x-velvet-token:".len()..].trim().to_string();
        }
        if let Some(v) = lower.strip_prefix("range:").and_then(|v| v.trim().strip_prefix("bytes=")) {
            if let Some((a, b)) = v.split(',').next().unwrap_or("").split_once('-') {
                range = a.trim().parse().ok().map(|a| (a, b.trim().parse().ok()));
            }
        }
        if lower.starts_with("x-velvet-have:") {
            have = h["x-velvet-have:".len()..].trim().to_string();
        }
    }
    // A picture's address can't carry a header: files take the token in the query too.
    if auth.is_empty() {
        if let Some(t) = target.split_once('?').and_then(|(_, q)| query(q, "t")) {
            auth = t.to_string();
        }
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let (path, q) = target.split_once('?').unwrap_or((target, ""));

    if method == "GET" && (path == "/" || path == "/index.html") {
        return respond(&mut s, "200 OK", "text/html; charset=utf-8", PAGE.as_bytes());
    }
    if method == "GET" && path == "/manifest.json" {
        return respond(&mut s, "200 OK", "application/manifest+json", MANIFEST.as_bytes());
    }
    if !same(&auth, token) {
        thread::sleep(Duration::from_millis(400));
        return respond(&mut s, "401 Unauthorized", "text/plain", b"pair again: scan the QR code in Velvet");
    }
    let panes = reg.lock().map(|p| p.clone()).unwrap_or_default();
    let find = |q: &str| query(q, "id").and_then(|v| v.parse::<u64>().ok()).and_then(|id| panes.iter().find(|p| p.id == id).cloned());

    match (method, path) {
        ("GET", "/api/panes") => {
            let list: Vec<serde_json::Value> = panes
                .iter()
                .map(|p| serde_json::json!({ "id": p.id, "title": p.title, "agent": p.agent, "busy": p.busy, "attention": p.attention }))
                .collect();
            respond(&mut s, "200 OK", "application/json", serde_json::Value::Array(list).to_string().as_bytes())
        }
        ("GET", "/api/screen") => {
            let Some(p) = find(q) else { return respond(&mut s, "404 Not Found", "text/plain", b"no such pane") };
            // ?hist=N brings scrollback too, so the phone can scroll up through it.
            let hist = query(q, "hist").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(3000);
            // The phone says how many cells it fits: the pane redraws at that size.
            let num = |k| query(q, k).and_then(|v| v.parse::<usize>().ok());
            if let (Some(c), Some(r)) = (num("cols"), num("rows")) {
                p.handle.fit(c, r);
            }
            let (rows, cur) = p.handle.snapshot_hist(hist);
            let rows: Vec<serde_json::Value> = rows
                .into_iter()
                .map(|runs| serde_json::Value::Array(runs.into_iter().map(|(t, c, b)| serde_json::json!([t, c, b])).collect()))
                .collect();
            let v = serde_json::json!({ "rows": rows, "cursor": [cur.0, cur.1] }).to_string();
            // Nothing changed since the phone's last copy: answer empty (saves the mobile data on a tunnel).
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&v, &mut hs);
            let tag = format!("{:x}", std::hash::Hasher::finish(&hs));
            if have == tag {
                return respond(&mut s, "204 No Content", "text/plain", b"");
            }
            let body = format!("{{\"h\":\"{tag}\",{}", &v[1..]);
            respond(&mut s, "200 OK", "application/json", body.as_bytes())
        }
        ("GET", "/api/chat") => {
            // The whole conversation of the claude in this pane (from its transcript), not just the screen.
            let Some(p) = find(q) else { return respond(&mut s, "404 Not Found", "text/plain", b"no such pane") };
            let n = query(q, "n").and_then(|v| v.parse::<usize>().ok()).unwrap_or(150).min(600);
            let (fg, cwd) = p.handle.foreground();
            let screen: Vec<String> = p.handle.snapshot().0.into_iter().map(|runs| runs.into_iter().map(|r| r.0).collect::<String>()).collect();
            let Some(msgs) = (match cwd { Some(c) => crate::chat::messages(p.id, fg, c, &screen, n), None => None }) else {
                return respond(&mut s, "204 No Content", "text/plain", b"");
            };
            let v = serde_json::json!({ "m": msgs }).to_string();
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&v, &mut hs);
            let tag = format!("{:x}", std::hash::Hasher::finish(&hs));
            if have == tag {
                return respond(&mut s, "304 Not Modified", "text/plain", b"");
            }
            let body = format!("{{\"h\":\"{tag}\",{}", &v[1..]);
            respond(&mut s, "200 OK", "application/json", body.as_bytes())
        }
        ("POST", "/api/input") => {
            let Some(p) = find(q) else { return respond(&mut s, "404 Not Found", "text/plain", b"no such pane") };
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            if let Some(t) = v["text"].as_str().filter(|t| !t.is_empty()) {
                p.handle.paste(t);
            }
            if let Some(k) = v["key"].as_str() {
                let bytes: &[u8] = match k {
                    "enter" => b"\r",
                    "esc" => b"\x1b",
                    "tab" => b"\t",
                    "shift-tab" => b"\x1b[Z",
                    "up" => b"\x1b[A",
                    "down" => b"\x1b[B",
                    "right" => b"\x1b[C",
                    "left" => b"\x1b[D",
                    "backspace" => b"\x7f",
                    "ctrl-c" => b"\x03",
                    "ctrl-d" => b"\x04",
                    _ => b"",
                };
                if !bytes.is_empty() {
                    // Give a paste a beat to land before its Enter.
                    if v["text"].is_string() {
                        thread::sleep(Duration::from_millis(40));
                    }
                    p.handle.write(bytes.to_vec());
                }
            }
            respond(&mut s, "200 OK", "application/json", b"{}")
        }
        // The page asks which build it is talking to: a Velvet update reloads it by itself.
        ("GET", "/api/build") => respond(&mut s, "200 OK", "text/plain", page_build().to_string().as_bytes()),
        ("GET", "/api/inbox") => {
            let list: Vec<serde_json::Value> = INBOX
                .lock()
                .map(|i| {
                    i.iter()
                        .filter(|x| !x.seen && x.at.elapsed() < Duration::from_secs(1800))
                        .map(|x| serde_json::json!({ "id": x.id, "name": x.name, "image": mime_of(&x.name).starts_with("image/"), "mime": mime_of(&x.name) }))
                        .collect()
                })
                .unwrap_or_default();
            respond(&mut s, "200 OK", "application/json", serde_json::Value::Array(list).to_string().as_bytes())
        }
        ("GET", "/api/file") => {
            let id: u64 = query(q, "id").and_then(|v| v.parse().ok()).unwrap_or(0);
            let found = INBOX.lock().ok().and_then(|i| i.iter().find(|x| x.id == id).map(|x| (x.name.clone(), x.path.clone())));
            let Some((name, path)) = found else { return respond(&mut s, "404 Not Found", "text/plain", b"gone") };
            // ?dl=1: Safari downloads it (the "Download" prompt) instead of showing it.
            send_file(&mut s, &path, &name, range, query(q, "dl").is_some())
        }
        ("POST", "/api/inbox/done") => {
            let id: u64 = query(q, "id").and_then(|v| v.parse().ok()).unwrap_or(0);
            if let Ok(mut i) = INBOX.lock() {
                i.iter_mut().filter(|x| x.id == id).for_each(|x| x.seen = true);
            }
            respond(&mut s, "200 OK", "application/json", b"{}")
        }
        _ => respond(&mut s, "404 Not Found", "text/plain", b"not found"),
    }
}

const MANIFEST: &str = r##"{"name":"Velvet","short_name":"Velvet","display":"standalone","background_color":"#000000","theme_color":"#000000","start_url":"/"}"##;

const PAGE: &str = include_str!("remote.html");

fn page_build() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    PAGE.hash(&mut h);
    h.finish() % 1_000_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves one connection the way `Server::start` does: from a non-blocking listener.
    fn serve(token: &'static str) -> u16 {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        thread::spawn(move || loop {
            if let Ok((st, _)) = l.accept() {
                let reg: Registry = Arc::new(Mutex::new(vec![]));
                let _ = handle(st, token, &reg);
                return;
            }
            thread::sleep(Duration::from_millis(5));
        });
        port
    }

    fn ask(port: u16, parts: &[&[u8]]) -> Vec<u8> {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        for p in parts {
            c.write_all(p).unwrap();
            thread::sleep(Duration::from_millis(200));
        }
        let mut out = vec![];
        c.read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn request_in_pieces_still_gets_an_answer() {
        let port = serve("tok");
        let out = ask(port, &[b"POST /api/input?id=9 HTTP/1.1\r\n", b"X-Velvet-Token: tok\r\nContent-Length: 2\r\n\r\n", b"{}"]);
        assert!(out.starts_with(b"HTTP/1.1 404"), "{}", String::from_utf8_lossy(&out));
    }

    #[test]
    fn big_file_arrives_whole_and_ranges_work() {
        let dir = std::env::temp_dir().join(format!("velvet-remote-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("v.mp4");
        let data: Vec<u8> = (0..12_000_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        offer(&[path.clone()]);
        let id = INBOX.lock().unwrap().iter().find(|x| x.path == path).unwrap().id;

        let port = serve("tok");
        let req = format!("GET /api/file?id={id}&t=tok HTTP/1.1\r\n\r\n");
        let out = ask(port, &[req.as_bytes()]);
        let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(out.len() - at, data.len());

        let port = serve("tok");
        let req = format!("GET /api/file?id={id}&t=tok HTTP/1.1\r\nRange: bytes=100-199\r\n\r\n");
        let out = ask(port, &[req.as_bytes()]);
        assert!(out.starts_with(b"HTTP/1.1 206"));
        let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(&out[at..], &data[100..200]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
