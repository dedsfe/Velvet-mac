//! `velvet web …`: an agent in a terminal pane drives the browser pane beside it.
//!
//! The socket thread composes each command out of small steps that run on the main
//! thread (`Op`): load a page, run a script, a real mouse click, a snapshot. The workspace
//! picks the steps up from `Shared::web` and answers through the channel.

use std::{sync::mpsc, time::Duration};

use crate::team::Registry;

pub enum Op {
    /// Loads `url` (a new browser pane if `new`, or if there is none yet). Answers the pane id.
    Open { url: String, new: bool },
    /// Runs an async function body in the page; answers what it returns (as text/JSON).
    Js(String),
    /// A real click at page point (x, y).
    Click(f64, f64),
    /// Saves a PNG of the page at this path.
    Shot(String),
    Back,
    Forward,
    Reload,
    /// "url\ttitle\tloading(0/1)".
    State,
    /// Makes pane N the one `velvet web` talks to.
    Use(u64),
    /// Every browser pane: "id\turl\ttitle" lines, the one in use marked with *.
    Tabs,
    /// Puts these cookies into the browser's store; answers how many.
    Cookies(Vec<crate::cookies::Cookie>),
    /// Drives Velvet itself (`velvet new`, `velvet size`…): the verb, the pane it's about, the rest.
    Ui { verb: String, pane: Option<u64>, rest: Vec<String> },
    /// Closes browser tab N (or the one in use).
    CloseTab(Option<u64>),
    /// Brings browser tab N to the front (the user sees it; browser mode switches to it).
    Show(u64),
}

pub struct Job {
    pub op: Op,
    /// The pane that asked (to open the browser beside it).
    pub from: Option<u64>,
    pub reply: mpsc::Sender<Result<String, String>>,
}

fn ask(reg: &Registry, from: Option<u64>, op: Op, wait: Duration) -> Result<String, String> {
    let (tx, rx) = mpsc::channel();
    reg.lock().map_err(|_| "busy".to_string())?.web.push(Job { op, from, reply: tx });
    rx.recv_timeout(wait).map_err(|_| "the browser didn't answer in time".to_string())?
}

/// `velvet new/size/float/…`: asks the app to do it.
pub fn ui(reg: &Registry, from: Option<u64>, verb: &str, pane: Option<u64>, rest: Vec<String>) -> Result<String, String> {
    ask(reg, from, Op::Ui { verb: verb.to_string(), pane, rest }, Duration::from_secs(10))
}

fn js(reg: &Registry, from: Option<u64>, body: &str) -> Result<String, String> {
    match ask(reg, from, Op::Js(body.to_string()), Duration::from_secs(30)) {
        // The page was asleep (memory saver): it's loading again; wait, then ask once more.
        Err(e) if e == "WAKING" => {
            settle(reg, from, Duration::from_secs(20));
            ask(reg, from, Op::Js(body.to_string()), Duration::from_secs(30))
        }
        r => r,
    }
}

/// Waits for the page to finish loading (and settle a little).
fn settle(reg: &Registry, from: Option<u64>, max: Duration) {
    let t = std::time::Instant::now();
    std::thread::sleep(Duration::from_millis(250));
    while t.elapsed() < max {
        match ask(reg, from, Op::State, Duration::from_secs(5)) {
            Ok(s) if s.split('\t').nth(2) == Some("0") => break,
            Err(_) => break,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let _ = js(reg, from, "await new Promise(r => setTimeout(r, 120)); return document.readyState");
}

/// Numbers everything you can click or type in, and describes the page in plain text.
const SNAPSHOT: &str = r#"
const W = window, D = document;
const vis = (el) => {
  const r = el.getBoundingClientRect();
  if (r.width < 2 || r.height < 2) return false;
  const s = getComputedStyle(el);
  return s.visibility !== 'hidden' && s.display !== 'none' && Number(s.opacity) > 0.05;
};
const sel = 'a[href],button,input:not([type=hidden]),textarea,select,summary,[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[role=radio],[role=switch],[role=option],[role=combobox],[role=textbox],[contenteditable=""],[contenteditable=true],[onclick],[tabindex]:not([tabindex="-1"])';
const all = [];
const walk = (root) => {
  root.querySelectorAll(sel).forEach((el) => all.push(el));
  root.querySelectorAll('*').forEach((el) => { if (el.shadowRoot) walk(el.shadowRoot); });
};
walk(D);
D.querySelectorAll('iframe').forEach((f) => { try { if (f.contentDocument) walk(f.contentDocument); } catch (_) {} });
W.__velvet = [];
const seen = new Set();
const lines = [];
const label = (el) => {
  if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT') {
    const lab = el.labels && el.labels[0] ? el.labels[0].innerText : '';
    const f = (el.getAttribute('aria-label') || lab || el.getAttribute('placeholder') || el.getAttribute('name') || el.id || (el.type === 'submit' ? el.value : '') || '').replace(/\s+/g, ' ').trim();
    if (f) return f.slice(0, 90);
  }
  const t = (el.getAttribute('aria-label') || el.getAttribute('title') || el.innerText || el.value || el.getAttribute('placeholder') || el.getAttribute('alt') || el.getAttribute('name') || '').replace(/\s+/g, ' ').trim();
  if (t) return t.slice(0, 90);
  const img = el.querySelector && el.querySelector('img[alt],svg[aria-label]');
  return img ? (img.getAttribute('alt') || img.getAttribute('aria-label') || '').slice(0, 90) : '';
};
for (const el of all) {
  if (seen.has(el) || !vis(el)) continue;
  seen.add(el);
  const n = W.__velvet.push(el);
  const tag = el.tagName.toLowerCase();
  const role = el.getAttribute('role');
  let kind = role || tag;
  if (tag === 'input') kind = 'input ' + (el.type || 'text');
  if (tag === 'a') kind = 'link';
  if (el.isContentEditable && tag !== 'input' && tag !== 'textarea') kind = 'editable';
  let extra = '';
  if (tag === 'input' || tag === 'textarea') {
    if (el.type === 'checkbox' || el.type === 'radio') extra = el.checked ? ' [checked]' : ' [unchecked]';
    else if (el.value) extra = ' = "' + (el.type === 'password' ? '•••' : el.value.slice(0, 60)) + '"';
  }
  if (tag === 'select') extra = ' = "' + ((el.selectedOptions[0] || {}).text || '') + '" options: ' + [...el.options].slice(0, 12).map((o) => o.text.trim()).join(' | ');
  if (tag === 'a') { const h = el.getAttribute('href') || ''; if (h && !h.startsWith('javascript')) extra += ' → ' + h.slice(0, 80); }
  const r = el.getBoundingClientRect();
  const off = r.bottom < 0 || r.top > innerHeight ? ' (offscreen)' : '';
  if (el === D.activeElement) extra += ' [focused]';
  if (el.disabled) extra += ' [disabled]';
  lines.push('[' + n + '] ' + kind + ' "' + label(el) + '"' + extra + off);
}
const text = (D.body ? D.body.innerText : '').replace(/\n{3,}/g, '\n\n').trim();
const max = __MAX__;
const scroll = Math.round(scrollY) + '/' + Math.max(0, D.documentElement.scrollHeight - innerHeight);
return 'Page: ' + D.title + '\nURL: ' + location.href + '\nScroll: ' + scroll + ' px\n\nElements (use the number with click/type):\n' + lines.join('\n') + '\n\nText:\n' + (text.length > max ? text.slice(0, max) + '\n… (' + (text.length - max) + ' more characters: velvet web text)' : text);
"#;

/// Finds element N (from the last read), or the first visible one whose text matches.
const FIND: &str = r#"
const want = __WANT__;
let el = null;
if (/^\d+$/.test(want)) el = (window.__velvet || [])[Number(want) - 1];
if (!el) {
  const q = want.toLowerCase();
  const cands = [...document.querySelectorAll('a,button,input,textarea,select,[role],[onclick],label,summary,[contenteditable]')].filter((e) => e.type !== 'hidden');
  const say = (e) => [e.innerText, e.value, e.getAttribute('aria-label'), e.getAttribute('placeholder'), e.getAttribute('name'), e.id, e.getAttribute('title'), e.getAttribute('alt')].filter(Boolean).map((t) => String(t).trim().toLowerCase());
  el = cands.find((e) => say(e).some((t) => t === q)) || cands.find((e) => say(e).some((t) => t.includes(q)));
  // A <label> stands for its field.
  if (el && el.tagName === 'LABEL' && el.control) el = el.control;
}
if (!el) throw new Error('no element ' + want + ' (run velvet web read for fresh numbers)');
"#;

const USAGE: &str = "usage: velvet web open <url> [--new] | read | text | click <n|text> | type <n|text> \"text\" [--enter] | press <key> | select <n> \"option\" | scroll [down|up|top|bottom|<n|text>] | hover <n> | wait [seconds|\"text\"] | js \"code\" | shot [file.png] | upload <file>… [--to <n>] | back | forward | reload | url | tabs | use <pane> | show <pane> | close [pane] | cookies [list|<browser>|all]\n";

/// Reads each browser's cookies and hands them to the app; one line per browser.
pub fn import(reg: &Registry, from: Option<u64>, pick: &[crate::cookies::Source]) -> Result<String, String> {
    import_with(reg, from, pick, &[])
}

/// `brought`: cookies the `velvet` command already read itself (it may be allowed where the app isn't).
pub fn import_with(reg: &Registry, from: Option<u64>, pick: &[crate::cookies::Source], brought: &[(String, Vec<crate::cookies::Cookie>)]) -> Result<String, String> {
    let mut lines = vec![];
    let mut any = false;
    for src in pick {
        let mine = brought.iter().find(|b| b.0 == src.name).map(|b| Ok(b.1.clone()));
        match mine.unwrap_or_else(|| crate::cookies::read(src)) {
            Ok(c) => {
                let total = c.len();
                let n = ask(reg, from, Op::Cookies(c), Duration::from_secs(30)).unwrap_or_default();
                any = true;
                lines.push(format!("{}: {n} logins/cookies brought in (of {total})", src.name));
            }
            Err(e) => lines.push(format!("{}: {e}", src.name)),
        }
    }
    if any { Ok(lines.join("\n")) } else { Err(lines.join("\n")) }
}

fn quote(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

fn b64(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn find(want: &str) -> String {
    FIND.replace("__WANT__", &quote(want))
}

/// Runs one `velvet web …` command; the text the agent sees.
pub fn command(reg: &Registry, from: Option<u64>, args: &[String], brought: &[(String, Vec<crate::cookies::Cookie>)]) -> Result<String, String> {
    let sub = args.first().map(String::as_str).unwrap_or("read");
    let rest = |i: usize| args.get(i..).map(|a| a.join(" ")).unwrap_or_default();
    let read = |max: usize| js(reg, from, &SNAPSHOT.replace("__MAX__", &max.to_string()));
    match sub {
        "open" | "go" | "goto" => {
            let new = args.iter().any(|a| a == "--new");
            let url = args[1..].iter().filter(|a| *a != "--new").cloned().collect::<Vec<_>>().join(" ");
            if url.trim().is_empty() {
                return Err("open what? velvet web open <url>".into());
            }
            ask(reg, from, Op::Open { url: crate::web::normalize(&url), new }, Duration::from_secs(10))?;
            settle(reg, from, Duration::from_secs(20));
            read(4000)
        }
        "read" | "look" | "snapshot" => read(4000),
        "text" => js(reg, from, "return (document.body ? document.body.innerText : '').trim()"),
        "html" => js(reg, from, "return document.documentElement.outerHTML.slice(0, 200000)"),
        "url" => ask(reg, from, Op::State, Duration::from_secs(5)).map(|s| {
            let mut p = s.split('\t');
            format!("{}\n{}", p.next().unwrap_or(""), p.next().unwrap_or(""))
        }),
        "click" | "tap" => {
            let want = rest(1);
            // Where it is on screen, after scrolling it into view; then a real click there.
            let at = js(reg, from, &format!("{}\nel.scrollIntoView({{block:'center', inline:'center'}}); await new Promise(r => setTimeout(r, 80)); const r = el.getBoundingClientRect(); let x = r.left + r.width / 2, y = r.top + r.height / 2; const top = document.elementFromPoint(x, y); const hit = top && (top === el || el.contains(top) || top.contains(el)); return JSON.stringify({{x, y, hit, frame: el.ownerDocument !== document}})", find(&want)))?;
            let v: serde_json::Value = serde_json::from_str(&at).unwrap_or_default();
            let (x, y) = (v["x"].as_f64().unwrap_or(0.), v["y"].as_f64().unwrap_or(0.));
            if v["hit"].as_bool() == Some(true) && v["frame"].as_bool() != Some(true) {
                ask(reg, from, Op::Click(x, y), Duration::from_secs(5))?;
            } else {
                // Covered by something, or inside a frame: click it from the page itself.
                js(reg, from, &format!("{}\n['pointerdown','mousedown','pointerup','mouseup'].forEach(t => el.dispatchEvent(new MouseEvent(t, {{bubbles:true, cancelable:true, view:window}}))); el.click(); return 1", find(&want)))?;
            }
            settle(reg, from, Duration::from_secs(10));
            Ok(format!("clicked {want}\n\n{}", read(2500)?))
        }
        "hover" => {
            let want = rest(1);
            js(reg, from, &format!("{}\nel.scrollIntoView({{block:'center'}}); ['pointerover','pointerenter','mouseover','mouseenter','pointermove','mousemove'].forEach(t => el.dispatchEvent(new MouseEvent(t, {{bubbles:true, view:window}}))); return 1", find(&want)))?;
            std::thread::sleep(Duration::from_millis(300));
            read(2500)
        }
        "type" | "fill" => {
            let enter = args.iter().any(|a| a == "--enter" || a == "--submit");
            let words: Vec<&String> = args[1..].iter().filter(|a| *a != "--enter" && *a != "--submit").collect();
            let Some(want) = words.first() else { return Err("type where? velvet web type <n> \"text\"".into()) };
            let text = words[1..].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
            // The way React & co. notice: the native value setter, then input/change events.
            let body = format!(
                "{}\nel.scrollIntoView({{block:'center'}}); el.focus(); const t = {};
                if (el.isContentEditable) {{ document.execCommand('selectAll', false, null); document.execCommand('insertText', false, t); }}
                else if ('value' in el) {{
                  const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : el.tagName === 'SELECT' ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
                  const set = Object.getOwnPropertyDescriptor(proto, 'value').set;
                  set.call(el, t);
                  el.dispatchEvent(new InputEvent('input', {{bubbles:true, inputType:'insertText', data:t}}));
                  el.dispatchEvent(new Event('change', {{bubbles:true}}));
                }} else throw new Error('that element takes no text');
                if ({enter}) {{
                  const o = {{key:'Enter', code:'Enter', keyCode:13, which:13, bubbles:true, cancelable:true}};
                  const go = el.dispatchEvent(new KeyboardEvent('keydown', o));
                  el.dispatchEvent(new KeyboardEvent('keypress', o));
                  el.dispatchEvent(new KeyboardEvent('keyup', o));
                  if (go && el.form) {{ el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit(); }}
                }}
                return 1",
                find(want),
                quote(&text)
            );
            js(reg, from, &body)?;
            if enter {
                settle(reg, from, Duration::from_secs(15));
            }
            Ok(format!("typed into {want}\n\n{}", read(2500)?))
        }
        "select" => {
            let want = args.get(1).cloned().unwrap_or_default();
            let opt = rest(2);
            js(reg, from, &format!("{}\nconst o = [...el.options].find(o => o.text.trim().toLowerCase() === {q}.toLowerCase() || o.value === {q}) || [...el.options].find(o => o.text.toLowerCase().includes({q}.toLowerCase())); if (!o) throw new Error('no option ' + {q}); el.value = o.value; el.dispatchEvent(new Event('input', {{bubbles:true}})); el.dispatchEvent(new Event('change', {{bubbles:true}})); return o.text", find(&want), q = quote(&opt)))
                .map(|t| format!("picked {t}"))
        }
        "press" | "key" => {
            let k = rest(1);
            let (key, code) = match k.to_lowercase().as_str() {
                "enter" | "return" => ("Enter", 13),
                "tab" => ("Tab", 9),
                "esc" | "escape" => ("Escape", 27),
                "down" => ("ArrowDown", 40),
                "up" => ("ArrowUp", 38),
                "left" => ("ArrowLeft", 37),
                "right" => ("ArrowRight", 39),
                "backspace" => ("Backspace", 8),
                "space" => (" ", 32),
                "pagedown" => ("PageDown", 34),
                "pageup" => ("PageUp", 33),
                _ => return Err(format!("unknown key {k} (enter, tab, esc, up, down, left, right, backspace, space, pagedown, pageup)")),
            };
            js(reg, from, &format!(
                "const el = document.activeElement || document.body; const o = {{key:{key}, code:{key}, keyCode:{code}, which:{code}, bubbles:true, cancelable:true}};
                const go = el.dispatchEvent(new KeyboardEvent('keydown', o)); el.dispatchEvent(new KeyboardEvent('keypress', o)); el.dispatchEvent(new KeyboardEvent('keyup', o));
                if (go && {code} === 13 && el.form) el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit();
                if (go && {code} === 9) {{ const f = [...document.querySelectorAll('a[href],button,input,textarea,select,[tabindex]:not([tabindex=\"-1\"])')].filter(e => !e.disabled); const i = f.indexOf(el); if (f[i + 1]) f[i + 1].focus(); }}
                if (go && ({code} === 34 || {code} === 33)) scrollBy(0, ({code} === 34 ? 1 : -1) * innerHeight * 0.85);
                return 1",
                key = quote(key)
            ))?;
            settle(reg, from, Duration::from_secs(8));
            read(2500)
        }
        "scroll" => {
            let w = rest(1);
            let body = match w.as_str() {
                "" | "down" => "scrollBy(0, innerHeight * 0.85); return 1".to_string(),
                "up" => "scrollBy(0, -innerHeight * 0.85); return 1".to_string(),
                "top" => "scrollTo(0, 0); return 1".to_string(),
                "bottom" => "scrollTo(0, document.documentElement.scrollHeight); return 1".to_string(),
                _ => format!("{}\nel.scrollIntoView({{block:'center'}}); return 1", find(&w)),
            };
            js(reg, from, &body)?;
            std::thread::sleep(Duration::from_millis(250));
            read(2500)
        }
        "wait" => {
            let w = rest(1);
            if let Ok(secs) = w.parse::<f64>() {
                std::thread::sleep(Duration::from_secs_f64(secs.clamp(0., 60.)));
            } else if !w.is_empty() {
                let t = std::time::Instant::now();
                let probe = format!("return (document.body ? document.body.innerText : '').toLowerCase().includes({}.toLowerCase())", quote(&w));
                while t.elapsed() < Duration::from_secs(30) {
                    if js(reg, from, &probe).as_deref() == Ok("true") {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(400));
                }
            } else {
                settle(reg, from, Duration::from_secs(20));
            }
            read(2500)
        }
        "js" | "eval" => {
            let code = rest(1);
            // A bare expression is returned; a body with `return` runs as is.
            // A bare expression (or several statements) gives back its last value, like the console.
            let body = if code.contains("return") || code.contains("await") { code } else { format!("return eval({})", quote(&code)) };
            js(reg, from, &body)
        }
        "shot" | "screenshot" => {
            let path = args.get(1).cloned().unwrap_or_else(|| {
                let dir = std::env::temp_dir().join("velvet-web");
                let _ = std::fs::create_dir_all(&dir);
                let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                dir.join(format!("page-{t}.png")).to_string_lossy().to_string()
            });
            let path = if std::path::Path::new(&path).is_absolute() { path } else { std::env::current_dir().unwrap_or_default().join(path).to_string_lossy().to_string() };
            ask(reg, from, Op::Shot(path), Duration::from_secs(15)).map(|p| format!("saved {p} (open it to see the page)"))
        }
        "back" | "forward" | "reload" => {
            ask(reg, from, if sub == "back" { Op::Back } else if sub == "forward" { Op::Forward } else { Op::Reload }, Duration::from_secs(5))?;
            settle(reg, from, Duration::from_secs(15));
            read(2500)
        }
        "tabs" | "list" => ask(reg, from, Op::Tabs, Duration::from_secs(5)),
        "upload" | "attach" => {
            // velvet web upload <file>… [--to <n|text>]
            let mut files = vec![];
            let mut to = String::new();
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--to" && i + 1 < args.len() {
                    to = args[i + 1].clone();
                    i += 2;
                    continue;
                }
                files.push(args[i].clone());
                i += 1;
            }
            if files.is_empty() {
                return Err("upload what? velvet web upload <file> [--to <n|text>]".into());
            }
            let mut list = vec![];
            for f in &files {
                let bytes = std::fs::read(f).map_err(|e| format!("can't read {f}: {e}"))?;
                let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                list.push(format!("{{name:{}, type:{}, b64:{}}}", quote(&name), quote(mime(&name)), quote(&b64(&bytes))));
            }
            let pick = if to.is_empty() { "let el = null;".to_string() } else { find(&to) };
            let body = format!(
                "{pick}
                const dt = new DataTransfer();
                for (const f of [{}]) {{ const b = atob(f.b64); const u = new Uint8Array(b.length); for (let i = 0; i < b.length; i++) u[i] = b.charCodeAt(i); dt.items.add(new File([u], f.name, {{type: f.type}})); }}
                let input = el && el.type === 'file' ? el : (el && el.querySelector && el.querySelector('input[type=file]')) || document.querySelector('input[type=file]');
                if (input) {{ input.files = dt.files; input.dispatchEvent(new Event('input', {{bubbles:true}})); input.dispatchEvent(new Event('change', {{bubbles:true}})); return 'attached ' + dt.files.length + ' file(s) to the file picker'; }}
                const t = el || document.activeElement || document.body;
                t.dispatchEvent(new ClipboardEvent('paste', {{clipboardData: dt, bubbles:true, cancelable:true}}));
                t.dispatchEvent(new DragEvent('drop', {{dataTransfer: dt, bubbles:true, cancelable:true}}));
                return 'pasted/dropped ' + dt.files.length + ' file(s) on ' + (t.tagName || 'the page').toLowerCase()",
                list.join(",")
            );
            let r = js(reg, from, &body)?;
            std::thread::sleep(Duration::from_millis(800));
            Ok(format!("{r}\n\n{}", read(2500)?))
        }
        "close" => {
            let n = rest(1).trim().trim_start_matches("pane").trim().parse().ok();
            ask(reg, from, Op::CloseTab(n), Duration::from_secs(5))
        }
        "show" | "switch" => {
            let n: u64 = rest(1).trim().trim_start_matches("pane").trim().parse().map_err(|_| "show which tab? velvet web tabs".to_string())?;
            ask(reg, from, Op::Show(n), Duration::from_secs(5))
        }
        "use" => {
            let n: u64 = rest(1).trim().trim_start_matches("pane").trim().parse().map_err(|_| "use which pane? velvet web tabs".to_string())?;
            ask(reg, from, Op::Use(n), Duration::from_secs(5))
        }
        "cookies" | "logins" | "import" => {
            let what = if sub == "import" { rest(1) } else { args.get(1..).map(|a| a.iter().filter(|w| *w != "import").cloned().collect::<Vec<_>>().join(" ")).unwrap_or_default() };
            let found = crate::cookies::sources();
            if what.trim().is_empty() || what == "list" {
                let names: Vec<&str> = found.iter().map(|s| s.name).collect();
                return Ok(format!("browsers on this Mac: {}\nvelvet web cookies <browser|all> brings their logins in", names.join(", ")));
            }
            let pick: Vec<crate::cookies::Source> = if what.eq_ignore_ascii_case("all") { found } else { crate::cookies::find(&what).into_iter().collect() };
            if pick.is_empty() {
                return Err(format!("no browser called {what} here (velvet web cookies list)"));
            }
            import_with(reg, from, &pick, brought)
        }
        "help" | "-h" | "--help" => Ok(USAGE.to_string()),
        _ => Err(USAGE.to_string()),
    }
}

pub const GUIDE: &str = r#"
The browser (a real Safari engine in a Velvet pane the user watches):
  velvet web open <url>        opens it beside you (or reuses the browser pane) and shows the page
  velvet web open <url> --new  opens it in a NEW tab (keeps the current page open)
  velvet web upload <file>… [--to <n|text>]  attaches files to the page (the X/Instagram attach button, any file input; else pastes them)
  velvet web use <n>           picks browser tab n as the one velvet web commands talk to (without switching the user's tab)
  velvet web close [n]         closes browser tab n (or the one in use)
  velvet web read              the page: numbered elements [n] you can click/type, then its text
  velvet web click <n|text>    clicks element n (or the one with that text), then shows the page
  velvet web type <n> "text" [--enter]   fills a field (--enter submits)
  velvet web press <key>       enter, tab, esc, up, down, pagedown…
  velvet web select <n> "option" · scroll [down|up|top|bottom|n] · hover <n> · wait [secs|"text"]
  velvet web js "code"         runs JavaScript in the page and prints the result (await works)
  velvet web shot [file.png]   saves a picture of the page (look at it when layout matters)
  velvet web back · forward · reload · url · text · tabs · use <pane>
  velvet web cookies <safari|chrome|arc|…|all>   brings the user's logins in from their browsers
It carries the user's own logins (cookies). Numbers change after each page change: read again.
"#;
