//! Brings your logins over: cookies from Safari and the Chromium browsers into
//! Velvet's browser (WebKit's own store, so they stay after a restart).

use std::path::{Path, PathBuf};

use objc::{class, msg_send, runtime::Object, sel, sel_impl};

#[derive(Clone, Debug)]
pub struct Cookie {
    pub domain: String,
    pub name: String,
    pub value: String,
    pub path: String,
    /// Unix seconds; 0 = for this session only.
    pub expires: f64,
    pub secure: bool,
    pub http_only: bool,
    /// "lax", "strict", "none" or "".
    pub same_site: &'static str,
}

impl Cookie {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "d": self.domain, "n": self.name, "v": self.value, "p": self.path, "e": self.expires, "s": self.secure, "h": self.http_only, "ss": self.same_site })
    }

    pub fn from_json(j: &serde_json::Value) -> Self {
        Cookie {
            domain: j["d"].as_str().unwrap_or("").into(),
            name: j["n"].as_str().unwrap_or("").into(),
            value: j["v"].as_str().unwrap_or("").into(),
            path: j["p"].as_str().unwrap_or("/").into(),
            expires: j["e"].as_f64().unwrap_or(0.),
            secure: j["s"].as_bool().unwrap_or(false),
            http_only: j["h"].as_bool().unwrap_or(false),
            same_site: match j["ss"].as_str().unwrap_or("") {
                "lax" => "lax",
                "strict" => "strict",
                "none" => "none",
                _ => "",
            },
        }
    }
}

/// A browser on this Mac we know how to read.
#[derive(Clone)]
pub struct Source {
    pub name: &'static str,
    /// Chromium: the data folder and the Keychain item holding the cookie key.
    dir: PathBuf,
    keychain: &'static str,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

const CHROMIUMS: &[(&str, &str, &str)] = &[
    ("Chrome", "Library/Application Support/Google/Chrome", "Chrome Safe Storage"),
    ("Arc", "Library/Application Support/Arc/User Data", "Arc Safe Storage"),
    ("Dia", "Library/Application Support/Dia/User Data", "Dia Safe Storage"),
    ("Brave", "Library/Application Support/BraveSoftware/Brave-Browser", "Brave Safe Storage"),
    ("Edge", "Library/Application Support/Microsoft Edge", "Microsoft Edge Safe Storage"),
    ("Vivaldi", "Library/Application Support/Vivaldi", "Vivaldi Safe Storage"),
    ("Opera", "Library/Application Support/com.operasoftware.Opera", "Opera Safe Storage"),
    ("Chromium", "Library/Application Support/Chromium", "Chromium Safe Storage"),
];

fn safari_file() -> Option<PathBuf> {
    [
        "Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies",
        "Library/Cookies/Cookies.binarycookies",
    ]
    .iter()
    .map(|p| home().join(p))
    .find(|p| p.is_file())
}

/// Browsers found on this Mac (Safari first).
pub fn sources() -> Vec<Source> {
    let mut v = vec![];
    if safari_file().is_some() || home().join("Library/Containers/com.apple.Safari").is_dir() {
        v.push(Source { name: "Safari", dir: PathBuf::new(), keychain: "" });
    }
    for (name, dir, key) in CHROMIUMS {
        let d = home().join(dir);
        if !chromium_files(&d).is_empty() {
            v.push(Source { name, dir: d, keychain: key });
        }
    }
    v
}

pub fn find(name: &str) -> Option<Source> {
    sources().into_iter().find(|s| s.name.eq_ignore_ascii_case(name.trim()))
}

/// Reads a browser's cookies (may ask for your Mac password for the Keychain).
pub fn read(src: &Source) -> Result<Vec<Cookie>, String> {
    if src.name == "Safari" {
        let f = safari_file().ok_or("Safari's cookies aren't there")?;
        let data = std::fs::read(&f).map_err(|_| {
            "Velvet can't read Safari's cookies yet: turn on System Settings › Privacy & Security › Full Disk Access › Velvet, then try again".to_string()
        })?;
        return parse_binarycookies(&data);
    }
    read_chromium(src)
}

// ---------- Safari: Cookies.binarycookies ----------

fn parse_binarycookies(d: &[u8]) -> Result<Vec<Cookie>, String> {
    let be = |i: usize| -> Option<u32> { Some(u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?)) };
    if d.get(0..4) != Some(b"cook") {
        return Err("that isn't a Safari cookie file".into());
    }
    let pages = be(4).ok_or("short file")? as usize;
    let mut sizes = vec![];
    for i in 0..pages {
        sizes.push(be(8 + i * 4).ok_or("short file")? as usize);
    }
    let mut at = 8 + pages * 4;
    let mut out = vec![];
    for size in sizes {
        let Some(page) = d.get(at..at + size) else { break };
        at += size;
        let le = |b: &[u8], i: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
        let n = le(page, 4).unwrap_or(0) as usize;
        for k in 0..n {
            let Some(off) = le(page, 8 + k * 4) else { break };
            let off = off as usize;
            let Some(clen) = le(page, off) else { continue };
            let Some(c) = page.get(off..off + clen as usize) else { continue };
            let flags = le(c, 8).unwrap_or(0);
            let s = |o: usize| -> String {
                let Some(p) = le(c, o) else { return String::new() };
                let tail = c.get(p as usize..).unwrap_or(&[]);
                let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
                String::from_utf8_lossy(&tail[..end]).into_owned()
            };
            let f64le = |o: usize| c.get(o..o + 8).and_then(|b| b.try_into().ok()).map(f64::from_le_bytes).unwrap_or(0.);
            // Apple counts from 2001.
            let exp = f64le(40);
            out.push(Cookie {
                domain: s(16),
                name: s(20),
                path: s(24),
                value: s(28),
                expires: if exp > 0. { exp + 978_307_200. } else { 0. },
                secure: flags & 1 != 0,
                http_only: flags & 4 != 0,
                same_site: "",
            });
        }
    }
    Ok(out)
}

// ---------- Chromium: SQLite + AES (key from the Keychain) ----------

fn chromium_files(dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if !(name == "Default" || name.starts_with("Profile ")) {
            continue;
        }
        for f in [p.join("Network/Cookies"), p.join("Cookies")] {
            if f.is_file() {
                v.push(f);
                break;
            }
        }
    }
    v
}

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    fn CCKeyDerivationPBKDF(alg: u32, pw: *const u8, pw_len: usize, salt: *const u8, salt_len: usize, prf: u32, rounds: u32, out: *mut u8, out_len: usize) -> i32;
    fn CCCrypt(op: u32, alg: u32, options: u32, key: *const u8, key_len: usize, iv: *const u8, data: *const u8, data_len: usize, out: *mut u8, out_cap: usize, moved: *mut usize) -> i32;
}

fn derive(password: &str) -> [u8; 16] {
    let mut k = [0u8; 16];
    // PBKDF2-HMAC-SHA1, salt "saltysalt", 1003 rounds: how Chromium keys its cookies on macOS.
    unsafe { CCKeyDerivationPBKDF(2, password.as_ptr(), password.len(), b"saltysalt".as_ptr(), 9, 1, 1003, k.as_mut_ptr(), 16) };
    k
}

fn decrypt(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0u8; data.len() + 16];
    let mut moved = 0usize;
    let iv = [b' '; 16];
    // Decrypt, AES-128, PKCS7.
    let r = unsafe { CCCrypt(1, 0, 1, key.as_ptr(), 16, iv.as_ptr(), data.as_ptr(), data.len(), out.as_mut_ptr(), out.len(), &mut moved) };
    (r == 0).then(|| {
        out.truncate(moved);
        out
    })
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}

pub fn sqlite_json(db: &Path, sql: &str) -> Result<Vec<serde_json::Value>, String> {
    // Read a copy: the browser may be open and holding the file.
    let tmp = std::env::temp_dir().join(format!("velvet-cookies-{}.db", std::process::id()));
    std::fs::copy(db, &tmp).map_err(|e| format!("couldn't read {}: {e}", db.display()))?;
    let out = std::process::Command::new("/usr/bin/sqlite3")
        .args(["-readonly", "-json"])
        .arg(&tmp)
        .arg(sql)
        .output()
        .map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&tmp);
    let out = out?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let t = String::from_utf8_lossy(&out.stdout);
    if t.trim().is_empty() {
        return Ok(vec![]);
    }
    serde_json::from_str(&t).map_err(|e| e.to_string())
}

fn read_chromium(src: &Source) -> Result<Vec<Cookie>, String> {
    let pw = std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-w", "-s", src.keychain])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .ok_or_else(|| format!("{} didn't let Velvet read its cookie key (click Allow on the Keychain prompt)", src.name))?;
    let key = derive(&pw);
    let mut out = vec![];
    for db in chromium_files(&src.dir) {
        let version = sqlite_json(&db, "select value from meta where key='version'")
            .ok()
            .and_then(|r| r.first().and_then(|v| v["value"].as_str().and_then(|s| s.parse::<u32>().ok())))
            .unwrap_or(0);
        let rows = sqlite_json(
            &db,
            "select host_key, name, path, expires_utc, is_secure, is_httponly, samesite, value, hex(encrypted_value) as ev from cookies",
        )?;
        for r in rows {
            let ev = unhex(r["ev"].as_str().unwrap_or(""));
            let value = if ev.len() > 3 && (ev.starts_with(b"v10") || ev.starts_with(b"v11")) {
                let Some(mut plain) = decrypt(&key, &ev[3..]) else { continue };
                // Newer Chromium puts a 32-byte hash of the domain in front.
                if version >= 24 && plain.len() >= 32 {
                    plain.drain(..32);
                }
                String::from_utf8_lossy(&plain).into_owned()
            } else {
                r["value"].as_str().unwrap_or("").to_string()
            };
            let num = |k: &str| r[k].as_i64().or_else(|| r[k].as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
            let exp = num("expires_utc");
            out.push(Cookie {
                domain: r["host_key"].as_str().unwrap_or("").to_string(),
                name: r["name"].as_str().unwrap_or("").to_string(),
                path: r["path"].as_str().unwrap_or("/").to_string(),
                value,
                // Chromium counts microseconds from 1601.
                expires: if exp > 0 { exp as f64 / 1e6 - 11_644_473_600. } else { 0. },
                secure: num("is_secure") != 0,
                http_only: num("is_httponly") != 0,
                same_site: match num("samesite") {
                    0 => "none",
                    1 => "lax",
                    2 => "strict",
                    _ => "",
                },
            });
        }
    }
    Ok(out)
}

// ---------- into WebKit ----------

unsafe fn ns(s: &str) -> *mut Object {
    let c = std::ffi::CString::new(s.replace('\0', "")).unwrap_or_default();
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

/// Puts cookies into Velvet's browser store (main thread). Answers how many went in.
pub fn install(cookies: &[Cookie]) -> usize {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.);
    let mut n = 0;
    unsafe {
        let store: *mut Object = msg_send![class!(WKWebsiteDataStore), defaultDataStore];
        let jar: *mut Object = msg_send![store, httpCookieStore];
        let nil: *mut Object = std::ptr::null_mut();
        for c in cookies {
            if c.name.is_empty() || c.domain.is_empty() || (c.expires > 0. && c.expires < now) {
                continue;
            }
            let d: *mut Object = msg_send![class!(NSMutableDictionary), dictionary];
            let set = |k: &str, v: *mut Object| {
                let _: () = msg_send![d, setObject: v forKey: ns(k)];
            };
            set("Domain", ns(&c.domain));
            set("Name", ns(&c.name));
            set("Value", ns(&c.value));
            set("Path", ns(if c.path.is_empty() { "/" } else { &c.path }));
            // A session cookie (most logins) would vanish when Velvet quits: keep it a month.
            let exp = if c.expires > 0. { c.expires } else { now + 30. * 86400. };
            let date: *mut Object = msg_send![class!(NSDate), dateWithTimeIntervalSince1970: exp];
            set("Expires", date);
            if c.secure {
                set("Secure", ns("TRUE"));
            }
            if c.http_only {
                set("HttpOnly", ns("TRUE"));
            }
            if !c.same_site.is_empty() && c.same_site != "none" {
                set("SameSite", ns(c.same_site));
            }
            let cookie: *mut Object = msg_send![class!(NSHTTPCookie), cookieWithProperties: d];
            if cookie.is_null() {
                continue;
            }
            let _: () = msg_send![jar, setCookie: cookie completionHandler: nil];
            n += 1;
        }
    }
    n
}
