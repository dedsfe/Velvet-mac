//! Browser panes: a real WKWebView laid over the pane's body, inside the main window.

use gpui::{Bounds, Pixels, Window};
use objc::{class, msg_send, runtime::Object, sel, sel_impl};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect { x: f64, y: f64, w: f64, h: f64 }

#[repr(C)]
#[derive(Clone, Copy)]
struct Point { x: f64, y: f64 }

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

pub struct WebView {
    /// The live page; null while it sleeps (its memory handed back to the Mac).
    view: Cell<*mut Object>,
    /// Where it goes back when it wakes: the window's content view, beside GPUI's view.
    parent: *mut Object,
    gpui_view: *mut Object,
    shown: Cell<Option<(i32, i32, i32, i32)>>,
    /// Where things float over the page (window points): cut out so they show on top.
    holes: RefCell<Vec<(i32, i32, i32, i32)>>,
    /// Off screen since when (None: on screen).
    hidden_at: Cell<Option<Instant>>,
    /// Kept while it sleeps (and for the sidebar/title).
    saved_url: RefCell<String>,
    saved_title: RefCell<String>,
    /// Playing sound/video or a half-filled form: don't put it to sleep.
    keep: Cell<bool>,
    probe: Cell<u64>,
    /// When the page last told us whether it's busy.
    answered: Cell<Option<Instant>>,
    blocker_on: Cell<bool>,
}

unsafe fn ns_string(s: &str) -> *mut Object {
    let c = std::ffi::CString::new(s).unwrap_or_default();
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

unsafe fn rust_string(ns: *mut Object) -> String {
    if ns.is_null() {
        return String::new();
    }
    let p: *const std::ffi::c_char = unsafe { msg_send![ns, UTF8String] };
    if p.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

/// Turns what the user typed into a URL: a domain gets https, anything else is searched.
/// localhost:3000, 127.0.0.1, 192.168.x.x, mac.local…
fn local(t: &str) -> bool {
    let host = t.split(['/', ':']).next().unwrap_or("");
    host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".test") || host == "0.0.0.0" || host.starts_with("127.") || host.starts_with("192.168.") || host.starts_with("10.") || (t.contains(':') && !host.contains('.') && !host.is_empty())
}

pub fn normalize(input: &str) -> String {
    let t = input.trim();
    if t.starts_with("http://") || t.starts_with("https://") || t.starts_with("file://") {
        t.to_string()
    } else if !t.contains(' ') && local(t) {
        // Dev servers on this machine or the network speak plain http.
        format!("http://{t}")
    } else if !t.contains(' ') && t.contains('.') {
        format!("https://{t}")
    } else {
        let q: String = t.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else if b == b' ' { "+".into() } else { format!("%{b:02X}") }).collect();
        format!("https://www.google.com/search?q={q}")
    }
}

/// A page off screen this long goes to sleep (unless it's playing or being filled in).
fn sleep_after() -> Duration {
    // VELVET_WEB_SLEEP=<secs> for testing.
    Duration::from_secs(std::env::var("VELVET_WEB_SLEEP").ok().and_then(|v| v.parse().ok()).unwrap_or(90))
}
const PROBE_BASE: u64 = 1 << 40;
static NEXT_PROBE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The compiled ad/tracker blocker (a WKContentRuleList), once WebKit has it ready.
static BLOCKER: std::sync::atomic::AtomicPtr<Object> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Ad networks and trackers, blocked when a page pulls them from another site.
const BLOCKED: &[&str] = &[
    "doubleclick.net", "googlesyndication.com", "googleadservices.com", "adservice.google.com", "google-analytics.com", "googletagservices.com",
    "amazon-adsystem.com", "adnxs.com", "adsrvr.org", "rubiconproject.com", "pubmatic.com", "openx.net", "criteo.com", "criteo.net",
    "taboola.com", "outbrain.com", "scorecardresearch.com", "quantserve.com", "moatads.com", "adform.net", "smartadserver.com",
    "casalemedia.com", "33across.com", "sharethrough.com", "teads.tv", "yieldmo.com", "media.net", "bidswitch.net", "lijit.com",
    "hotjar.com", "mouseflow.com", "fullstory.com", "crazyegg.com", "clarity.ms", "newrelic.com", "nr-data.net",
    "branch.io", "app-measurement.com", "adcolony.com", "applovin.com", "unityads.unity3d.com", "chartboost.com",
    "zemanta.com", "revcontent.com", "mgid.com", "propellerads.com", "popads.net", "popcash.net", "exoclick.com", "trafficjunky.net",
    "advertising.com", "yieldlab.net", "indexww.com", "contextweb.com", "gumgum.com", "triplelift.com", "sonobi.com", "district m.io",
    "quantcount.com", "chartbeat.com", "parsely.com", "segment.io", "mixpanel.com", "amplitude.com", "optimizely.com",
];

extern "C" fn rules_done(_b: *mut Block, list: *mut Object, _error: *mut Object) {
    if !list.is_null() {
        unsafe {
            let _: *mut Object = msg_send![list, retain];
        }
        BLOCKER.store(list, std::sync::atomic::Ordering::Release);
    }
}

thread_local! {
    static RULES_BLOCK: *const Block = global_block(rules_done as *const std::ffi::c_void);
}

/// Compiles the blocker once (WebKit caches it on disk; later launches are instant).
pub fn start_blocker() {
    let rules: Vec<serde_json::Value> = BLOCKED
        .iter()
        .filter(|d| !d.contains(' '))
        .map(|d| {
            let re = format!("^https?://([^/]+\\.)?{}[/:]", d.replace('.', "\\."));
            serde_json::json!({ "trigger": { "url-filter": re, "load-type": ["third-party"] }, "action": { "type": "block" } })
        })
        .collect();
    let json = serde_json::Value::Array(rules).to_string();
    unsafe {
        let store: *mut Object = msg_send![class!(WKContentRuleListStore), defaultStore];
        RULES_BLOCK.with(|b| {
            let _: () = msg_send![store, compileContentRuleListForIdentifier: ns_string("velvet-blocker-1") encodedContentRuleList: ns_string(&json) completionHandler: *b];
        });
    }
}

/// The Mac is short on memory (warning or worse).
pub fn memory_pressure() -> bool {
    let mut level: i32 = 0;
    let mut len = std::mem::size_of::<i32>();
    let name = c"kern.memorystatus_vm_pressure_level";
    let r = unsafe { libc::sysctlbyname(name.as_ptr(), &mut level as *mut i32 as *mut std::ffi::c_void, &mut len, std::ptr::null_mut(), 0) };
    r == 0 && level >= 2
}

pub const SAFARI_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

unsafe fn yes_number() -> *mut Object {
    unsafe { msg_send![class!(NSNumber), numberWithBool: true] }
}

// ---------- async JavaScript and snapshots, without a blocks crate ----------
//
// WebKit hands results to an Objective-C block. A global block (no captures) is just this
// struct; its results go to RESULTS, keyed by the job id the script itself returns.

#[repr(C)]
struct BlockDesc {
    reserved: u64,
    size: u64,
}

#[repr(C)]
struct Block {
    isa: *const std::ffi::c_void,
    flags: i32,
    reserved: i32,
    invoke: *const std::ffi::c_void,
    desc: *const BlockDesc,
}
unsafe impl Sync for Block {}

unsafe extern "C" {
    static _NSConcreteGlobalBlock: std::ffi::c_void;
}

static DESC: BlockDesc = BlockDesc { reserved: 0, size: std::mem::size_of::<Block>() as u64 };
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

/// Finished jobs: id → Ok(text) or Err(message).
pub static RESULTS: std::sync::Mutex<Vec<(u64, Result<String, String>)>> = std::sync::Mutex::new(vec![]);
/// A script that couldn't even run (syntax error) has no id to report: it lands here.
static LAST_ERROR: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Where the snapshot in flight is saved, and its job id.
static SHOT: std::sync::Mutex<Option<(u64, String)>> = std::sync::Mutex::new(None);

extern "C" fn js_done(_b: *mut Block, result: *mut Object, error: *mut Object) {
    unsafe {
        if !error.is_null() {
            let d: *mut Object = msg_send![error, localizedDescription];
            let info: *mut Object = msg_send![error, userInfo];
            let msg: *mut Object = if info.is_null() { std::ptr::null_mut() } else { msg_send![info, objectForKey: ns_string("WKJavaScriptExceptionMessage")] };
            let m = if msg.is_null() { rust_string(d) } else { rust_string(msg) };
            if let Ok(mut l) = LAST_ERROR.lock() {
                *l = m;
            }
            return;
        }
        if result.is_null() {
            return;
        }
        let is_str: bool = msg_send![result, isKindOfClass: class!(NSString)];
        if !is_str {
            return;
        }
        let text = rust_string(result);
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        let id = v["id"].as_u64().unwrap_or(0);
        let r = match v["err"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(match &v["v"] {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Null => String::new(),
                x => x.to_string(),
            }),
        };
        if let Ok(mut rs) = RESULTS.lock() {
            rs.push((id, r));
        }
        keep_focus();
    }
}

extern "C" fn shot_done(_b: *mut Block, image: *mut Object, error: *mut Object) {
    let Some((id, path)) = SHOT.lock().ok().and_then(|mut s| s.take()) else { return };
    let r = unsafe {
        if image.is_null() || !error.is_null() {
            Err("couldn't take the snapshot".to_string())
        } else {
            let tiff: *mut Object = msg_send![image, TIFFRepresentation];
            let rep: *mut Object = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
            let dict: *mut Object = msg_send![class!(NSDictionary), dictionary];
            let png: *mut Object = msg_send![rep, representationUsingType: 4u64 properties: dict];
            let ok: bool = msg_send![png, writeToFile: ns_string(&path) atomically: true];
            if ok { Ok(path) } else { Err("couldn't write the picture".into()) }
        }
    };
    if let Ok(mut rs) = RESULTS.lock() {
        rs.push((id, r));
    }
    keep_focus();
}

struct SyncBlock(Block);
unsafe impl Sync for SyncBlock {}
unsafe impl Send for SyncBlock {}

fn global_block(f: *const std::ffi::c_void) -> *const Block {
    // Leaked once per kind; global blocks are never copied or freed by the runtime.
    Box::leak(Box::new(SyncBlock(Block { isa: unsafe { &raw const _NSConcreteGlobalBlock }, flags: BLOCK_IS_GLOBAL, reserved: 0, invoke: f, desc: &DESC }))) as *const SyncBlock as *const Block
}

thread_local! {
    static JS_BLOCK: *const Block = global_block(js_done as *const std::ffi::c_void);
    static SHOT_BLOCK: *const Block = global_block(shot_done as *const std::ffi::c_void);
}

/// The page last clicked (its WKWebView), until Velvet takes it.
static CLICKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The WKWebView of the tab you're on right now (0 = a terminal, another tab, or a menu holds the keys).
static ACTIVE_WEB: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The page clicked since the last call, if any.
pub fn take_clicked() -> Option<usize> {
    match CLICKED.swap(0, std::sync::atomic::Ordering::AcqRel) {
        0 => None,
        v => Some(v),
    }
}

pub fn set_active_web(view_id: usize) {
    if CLICKED.load(std::sync::atomic::Ordering::Acquire) != 0 {
        return;
    }
    ACTIVE_WEB.store(view_id, std::sync::atomic::Ordering::Release);
    keep_focus();
}

/// Ensures no background WKWebView holds AppKit's firstResponder when you're on another tab.
pub fn keep_focus() {
    if CLICKED.load(std::sync::atomic::Ordering::Acquire) != 0 {
        return;
    }
    let allowed = ACTIVE_WEB.load(std::sync::atomic::Ordering::Acquire);
    let g = GPUI_VIEW.load(std::sync::atomic::Ordering::Acquire) as *mut Object;
    if g.is_null() {
        return;
    }
    unsafe {
        let win: *mut Object = msg_send![g, window];
        if win.is_null() {
            return;
        }
        let fr: *mut Object = msg_send![win, firstResponder];
        if fr.is_null() {
            return;
        }
        let is_view: bool = msg_send![fr, isKindOfClass: class!(NSView)];
        if !is_view {
            return;
        }
        let mut v = fr;
        let mut web_v: *mut Object = std::ptr::null_mut();
        while !v.is_null() {
            let w: bool = msg_send![v, isKindOfClass: class!(WKWebView)];
            if w {
                web_v = v;
                break;
            }
            v = msg_send![v, superview];
        }
        if !web_v.is_null() && web_v as usize != allowed {
            let target = if allowed != 0 { allowed as *mut Object } else { g };
            let _: bool = msg_send![win, makeFirstResponder: target];
        }
    }
}

/// Every click: if it lands on a page, that page gets the keyboard. AppKit doesn't always
/// move it on its own (the terminal kept eating Delete after you clicked a text box).
extern "C" fn click_seen(_b: *mut Block, ev: *mut Object) -> *mut Object {
    unsafe {
        let win: *mut Object = msg_send![ev, window];
        if win.is_null() {
            return ev;
        }
        let content: *mut Object = msg_send![win, contentView];
        let frame_view: *mut Object = msg_send![content, superview];
        let root = if frame_view.is_null() { content } else { frame_view };
        let loc: Point = msg_send![ev, locationInWindow];
        let mut v: *mut Object = msg_send![root, hitTest: loc];
        while !v.is_null() {
            let is_web: bool = msg_send![v, isKindOfClass: class!(WKWebView)];
            if is_web {
                ACTIVE_WEB.store(v as usize, std::sync::atomic::Ordering::Release);
                CLICKED.store(v as usize, std::sync::atomic::Ordering::Release);
                let fr: *mut Object = msg_send![win, firstResponder];
                // Already inside this page (one of its own views): leave it.
                let inside: bool = !fr.is_null() && { let is_view: bool = msg_send![fr, isKindOfClass: class!(NSView)]; is_view && { let d: bool = msg_send![fr, isDescendantOf: v]; d } };
                if !inside {
                    let _: bool = msg_send![win, makeFirstResponder: v];
                }
                break;
            }
            v = msg_send![v, superview];
        }
    }
    ev
}

/// Holes cut in each page (window coordinates, AppKit's bottom-left origin): clicks there go
/// to what floats on top instead of the page under it.
static HOLES: std::sync::Mutex<Vec<(usize, Vec<Rect>)>> = std::sync::Mutex::new(vec![]);
/// Spots where the mouse goes through every page to Velvet (the divider's grip), with
/// nothing cut out of the picture: window coords, bottom-left origin like HOLES.
static GRABS: std::sync::Mutex<Vec<Rect>> = std::sync::Mutex::new(vec![]);
static HIT_ORIG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn class_getMethodImplementation(cls: *const objc::runtime::Class, name: objc::runtime::Sel) -> usize;
    #[link_name = "class_replaceMethod"]
    fn replace_hit(cls: *const objc::runtime::Class, name: objc::runtime::Sel, imp: extern "C" fn(*mut Object, objc::runtime::Sel, Point) -> *mut Object, types: *const std::ffi::c_char) -> usize;
}

extern "C" fn web_hit(this: *mut Object, sel: objc::runtime::Sel, p: Point) -> *mut Object {
    unsafe {
        let mut holes = HOLES.lock().ok().and_then(|h| h.iter().find(|e| e.0 == this as usize).map(|e| e.1.clone())).unwrap_or_default();
        if let Ok(g) = GRABS.lock() {
            holes.extend(g.iter().copied());
        }
        if !holes.is_empty() {
            let sup: *mut Object = msg_send![this, superview];
            if !sup.is_null() {
                let nil: *mut Object = std::ptr::null_mut();
                let w: Point = msg_send![sup, convertPoint: p toView: nil];
                if holes.iter().any(|r| w.x >= r.x && w.x <= r.x + r.w && w.y >= r.y && w.y <= r.y + r.h) {
                    return std::ptr::null_mut();
                }
            }
        }
        let orig: extern "C" fn(*mut Object, objc::runtime::Sel, Point) -> *mut Object = std::mem::transmute(HIT_ORIG.load(std::sync::atomic::Ordering::Acquire));
        orig(this, sel, p)
    }
}

/// Velvet's own view (the one under every page), for shortcuts typed while a page has the keys.
static GPUI_VIEW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// ⌘V, ⌘C, ⌘X, ⌘A, ⌘Z while a page holds the keyboard: Velvet's own shortcuts would
/// grab them first (⌘V pasted into the terminal), so they go straight to the page.
extern "C" fn key_seen(_b: *mut Block, ev: *mut Object) -> *mut Object {
    unsafe {
        let win: *mut Object = msg_send![ev, window];
        if win.is_null() {
            return ev;
        }
        let fr: *mut Object = msg_send![win, firstResponder];
        if fr.is_null() {
            return ev;
        }
        let is_view: bool = msg_send![fr, isKindOfClass: class!(NSView)];
        if !is_view {
            return ev;
        }
        // Is the keyboard inside a page?
        let mut v = fr;
        let mut in_page = false;
        while !v.is_null() {
            let w: bool = msg_send![v, isKindOfClass: class!(WKWebView)];
            if w {
                in_page = true;
                break;
            }
            v = msg_send![v, superview];
        }
        if !in_page {
            return ev;
        }
        if CLICKED.load(std::sync::atomic::Ordering::Acquire) == 0 {
            let allowed = ACTIVE_WEB.load(std::sync::atomic::Ordering::Acquire);
            if v as usize != allowed {
                let target = if allowed != 0 { allowed as *mut Object } else { GPUI_VIEW.load(std::sync::atomic::Ordering::Acquire) as *mut Object };
                if !target.is_null() {
                    let _: bool = msg_send![win, makeFirstResponder: target];
                }
                return ev;
            }
        }
        // The text input context still belonged to the terminal: WebKit then never got
        // moveLeft:/deleteBackward: and typed the raw key into the page (arrows became boxes).
        let ctx: *mut Object = msg_send![fr, inputContext];
        let cur: *mut Object = msg_send![class!(NSTextInputContext), currentInputContext];
        if !ctx.is_null() && ctx != cur {
            if !cur.is_null() {
                let _: () = msg_send![cur, deactivate];
            }
            let _: () = msg_send![ctx, activate];
        }
        let flags: u64 = msg_send![ev, modifierFlags];
        // No Command: hand the key straight to the page. Through the window, arrows and
        // forward-delete got grabbed as key equivalents on the way and reached the page as
        // raw characters (boxes in X instead of moving the caret).
        if flags & (1 << 20) == 0 {
            let _: () = msg_send![fr, keyDown: ev];
            return std::ptr::null_mut();
        }
        let chars: *mut Object = msg_send![ev, charactersIgnoringModifiers];
        let key = rust_string(chars).to_lowercase();
        let (ctrl, alt, shift) = (flags & (1 << 18) != 0, flags & (1 << 19) != 0, flags & (1 << 17) != 0);
        // Velvet's shortcuts (⇧⌘F, ⇧⌘B, ⌘T...): the page would swallow them, so Velvet takes
        // the keys back and gets the press itself.
        let combo = format!("{}{}cmd+{}{}", if ctrl { "ctrl+" } else { "" }, if alt { "alt+" } else { "" }, if shift { "shift+" } else { "" }, key);
        let own = crate::keys::lookup(&combo).is_some() || (!ctrl && !alt && !shift && matches!(key.as_str(), "s" | "l"));
        if own {
            let g = GPUI_VIEW.load(std::sync::atomic::Ordering::Acquire) as *mut Object;
            if !g.is_null() {
                // With Velvet holding the keys, the press carries on to it as usual.
                let _: bool = msg_send![win, makeFirstResponder: g];
                return ev;
            }
        }
        if ctrl || alt {
            return ev;
        }
        let sel = match key.as_str() {
            "v" if shift => sel!(pasteAsPlainText:),
            "v" => sel!(paste:),
            "c" => sel!(copy:),
            "x" => sel!(cut:),
            "a" => sel!(selectAll:),
            "z" if shift => sel!(redo:),
            "z" => sel!(undo:),
            _ => return ev,
        };
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let nil: *mut Object = std::ptr::null_mut();
        let done: bool = msg_send![app, sendAction: sel to: nil from: nil];
        if done { std::ptr::null_mut() } else { ev }
    }
}

// ---------- the page's own dialogs: choosing files, links that open a new window ----------

/// "Choose file" on a page (X's attach button, any <input type=file>): the Finder panel.
extern "C" fn open_panel(_this: &Object, _sel: objc::runtime::Sel, _wv: *mut Object, params: *mut Object, _frame: *mut Object, done: *mut Object) {
    let done = done as *mut Block;
    unsafe {
        let panel: *mut Object = msg_send![class!(NSOpenPanel), openPanel];
        let many: bool = msg_send![params, allowsMultipleSelection];
        let dirs: bool = msg_send![params, allowsDirectories];
        let _: () = msg_send![panel, setAllowsMultipleSelection: many];
        let _: () = msg_send![panel, setCanChooseDirectories: dirs];
        let _: () = msg_send![panel, setCanChooseFiles: true];
        let r: i64 = msg_send![panel, runModal];
        let urls: *mut Object = if r == 1 { msg_send![panel, URLs] } else { std::ptr::null_mut() };
        let call: extern "C" fn(*mut Block, *mut Object) = std::mem::transmute((*done).invoke);
        call(done, urls);
    }
}

/// target=_blank and window.open: the page opens in this same pane instead of nowhere.
extern "C" fn new_window(_this: &Object, _sel: objc::runtime::Sel, wv: *mut Object, _cfg: *mut Object, action: *mut Object, _features: *mut Object) -> *mut Object {
    unsafe {
        let req: *mut Object = msg_send![action, request];
        if !req.is_null() {
            let _: *mut Object = msg_send![wv, loadRequest: req];
        }
    }
    std::ptr::null_mut()
}

/// The one UI delegate every page shares (WebKit keeps it weak, so it lives forever).
fn ui_delegate() -> *mut Object {
    static D: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = D.load(std::sync::atomic::Ordering::Acquire);
    if d != 0 {
        return d as *mut Object;
    }
    unsafe {
        let mut decl = objc::declare::ClassDecl::new("VelvetWebUI", class!(NSObject)).expect("VelvetWebUI");
        decl.add_method(sel!(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:), open_panel as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object, *mut Object));
        decl.add_method(sel!(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:), new_window as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object, *mut Object) -> *mut Object);
        let cls = decl.register();
        let o: *mut Object = msg_send![cls, new];
        D.store(o as usize, std::sync::atomic::Ordering::Release);
        o
    }
}

/// Starts watching clicks (once).
pub fn watch_clicks() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        // Pages let clicks through their holes.
        let cls = class!(WKWebView);
        HIT_ORIG.store(class_getMethodImplementation(cls, sel!(hitTest:)), std::sync::atomic::Ordering::Release);
        replace_hit(cls, sel!(hitTest:), web_hit, c"@@:{CGPoint=dd}".as_ptr());
        let b = global_block(click_seen as *const std::ffi::c_void);
        // NSEventMaskLeftMouseDown = 1 << 1.
        let m: *mut Object = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: 2u64 handler: b];
        let _: *mut Object = msg_send![m, retain];
        // NSEventMaskKeyDown = 1 << 10.
        let kb = global_block(key_seen as *const std::ffi::c_void);
        let k: *mut Object = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: (1u64 << 10) handler: kb];
        let _: *mut Object = msg_send![k, retain];
    });
}

/// The trackpad's pinch while the canvas is on: macOS sends it as its own "magnify" event,
/// which gpui never passes on, so it's caught here (summed until Velvet takes it).
static PINCH: std::sync::Mutex<Option<(f64, f64, f64)>> = std::sync::Mutex::new(None);
static PINCH_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Velvet says whether a board is showing (only then does the pinch zoom it).
pub fn pinch_wanted(on: bool) {
    PINCH_ON.store(on, std::sync::atomic::Ordering::Release);
}

/// The pinch since the last call: (how much, x, y in window points from the top left).
pub fn take_pinch() -> Option<(f32, f32, f32)> {
    PINCH.lock().ok()?.take().map(|(m, x, y)| (m as f32, x as f32, y as f32))
}

extern "C" fn pinch_seen(_b: *mut Block, ev: *mut Object) -> *mut Object {
    if !PINCH_ON.load(std::sync::atomic::Ordering::Acquire) {
        return ev;
    }
    unsafe {
        let win: *mut Object = msg_send![ev, window];
        if win.is_null() {
            return ev;
        }
        let m: f64 = msg_send![ev, magnification];
        let loc: Point = msg_send![ev, locationInWindow];
        let content: *mut Object = msg_send![win, contentView];
        let fr: Rect = msg_send![content, frame];
        let y = fr.h - loc.y;
        if let Ok(mut p) = PINCH.lock() {
            let sum = p.map(|q| q.0).unwrap_or(0.0) + m;
            *p = Some((sum, loc.x, y));
        }
    }
    // The board takes it: no page or terminal under the fingers zooms too.
    std::ptr::null_mut()
}

/// Starts catching the pinch (once).
pub fn watch_pinch() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        // NSEventMaskMagnify = 1 << NSEventTypeMagnify (30).
        let b = global_block(pinch_seen as *const std::ffi::c_void);
        let m: *mut Object = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: (1u64 << 30) handler: b];
        let _: *mut Object = msg_send![m, retain];
    });
}

pub fn take_last_error() -> String {
    LAST_ERROR.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()
}

pub fn take_result(id: u64) -> Option<Result<String, String>> {
    let mut rs = RESULTS.lock().ok()?;
    let i = rs.iter().position(|r| r.0 == id)?;
    Some(rs.remove(i).1)
}

impl WebView {
    /// Runs `body` (an async function body: `return …`, `await …` allowed) in the page.
    /// The answer arrives later through `take_result(id)`.
    pub fn run_js(&self, id: u64, body: &str) {
        let script = format!(
            "try {{ const __v = await (async () => {{ {body}\n }})(); return JSON.stringify({{id:{id}, v: (__v === undefined ? null : __v)}}); }} catch (e) {{ return JSON.stringify({{id:{id}, err: String(e && e.message || e)}}); }}"
        );
        unsafe {
            let args: *mut Object = msg_send![class!(NSDictionary), dictionary];
            let world: *mut Object = msg_send![class!(WKContentWorld), pageWorld];
            let nil: *mut Object = std::ptr::null_mut();
            JS_BLOCK.with(|b| {
                let _: () = msg_send![self.view.get(), callAsyncJavaScript: ns_string(&script) arguments: args inFrame: nil inContentWorld: world completionHandler: *b];
            });
        }
    }

    /// Saves what the page shows as a PNG; done through `take_result(id)`.
    pub fn snapshot(&self, id: u64, path: &str) {
        if let Ok(mut s) = SHOT.lock() {
            *s = Some((id, path.to_string()));
        }
        unsafe {
            let nil: *mut Object = std::ptr::null_mut();
            SHOT_BLOCK.with(|b| {
                let _: () = msg_send![self.view.get(), takeSnapshotWithConfiguration: nil completionHandler: *b];
            });
        }
    }

    /// A real (trusted) mouse click at page point (x, y), like your own hand on the trackpad.
    pub fn click_at(&self, x: f64, y: f64) {
        unsafe {
            let win: *mut Object = msg_send![self.view.get(), window];
            if win.is_null() {
                return;
            }
            let frame: Rect = msg_send![self.view.get(), frame];
            // View → window coordinates (the web view's superview is the window's content view).
            let p = Point { x: frame.x + x, y: frame.y + frame.h - y };
            let num: i64 = msg_send![win, windowNumber];
            let before: *mut Object = msg_send![win, firstResponder];
            let nil: *mut Object = std::ptr::null_mut();
            for (ty, n) in [(1u64, 0i64), (2u64, 1i64)] {
                // NSEventTypeLeftMouseDown = 1, LeftMouseUp = 2.
                let ev: *mut Object = msg_send![class!(NSEvent), mouseEventWithType: ty location: p modifierFlags: 0u64 timestamp: 0.0f64 windowNumber: num context: nil eventNumber: n clickCount: 1i64 pressure: 1.0f32];
                if ty == 1 {
                    let _: () = msg_send![self.view.get(), mouseDown: ev];
                } else {
                    let _: () = msg_send![self.view.get(), mouseUp: ev];
                }
            }
            // The click shouldn't pull the keyboard away from the terminal you're typing in.
            if !before.is_null() {
                let _: bool = msg_send![win, makeFirstResponder: before];
            }
            keep_focus();
        }
    }

    /// Takes the keyboard back from the page (so the address bar gets what you type).
    /// Which native page this is (matches what take_clicked returns).
    pub fn view_id(&self) -> usize {
        self.view.get() as usize
    }

    pub fn focus(&self) {
        let v = self.view.get();
        if v.is_null() {
            return;
        }
        ACTIVE_WEB.store(v as usize, std::sync::atomic::Ordering::Release);
        unsafe {
            let win: *mut Object = msg_send![v, window];
            if !win.is_null() {
                let _: bool = msg_send![win, makeFirstResponder: v];
            }
        }
    }

    pub fn release_keys(&self) {
        unsafe {
            let win: *mut Object = msg_send![self.gpui_view, window];
            if !win.is_null() {
                let _: bool = msg_send![win, makeFirstResponder: self.gpui_view];
            }
        }
    }

    pub fn forward(&self) {
        unsafe { let _: *mut Object = msg_send![self.view.get(), goForward]; }
    }

    pub fn loading(&self) -> bool {
        unsafe { msg_send![self.view.get(), isLoading] }
    }

    pub fn progress(&self) -> f64 {
        unsafe { msg_send![self.view.get(), estimatedProgress] }
    }

    pub fn can_back(&self) -> bool {
        unsafe { msg_send![self.view.get(), canGoBack] }
    }

    pub fn can_forward(&self) -> bool {
        unsafe { msg_send![self.view.get(), canGoForward] }
    }

    pub fn stop(&self) {
        unsafe { let _: () = msg_send![self.view.get(), stopLoading]; }
    }

    pub fn zoom(&self, by: f64) {
        unsafe {
            let z: f64 = msg_send![self.view.get(), pageZoom];
            let z = if by == 0.0 { 1.0 } else { (z + by).clamp(0.3, 3.0) };
            let _: () = msg_send![self.view.get(), setPageZoom: z];
        }
    }

    pub fn new(window: &Window, url: &str) -> Option<Self> {
        let RawWindowHandle::AppKit(h) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
        let gpui_view = h.ns_view.as_ptr() as *mut Object;
        GPUI_VIEW.store(gpui_view as usize, std::sync::atomic::Ordering::Release);
        let parent: *mut Object = unsafe { msg_send![gpui_view, superview] };
        if parent.is_null() {
            return None;
        }
        let me = WebView {
            view: Cell::new(std::ptr::null_mut()),
            parent,
            gpui_view,
            shown: Cell::new(None),
            holes: RefCell::new(vec![]),
            hidden_at: Cell::new(Some(Instant::now())),
            saved_url: RefCell::new(url.to_string()),
            saved_title: RefCell::new(String::new()),
            keep: Cell::new(false),
            probe: Cell::new(0),
            answered: Cell::new(None),
            blocker_on: Cell::new(false),
        };
        me.make_view();
        me.load(url);
        Some(me)
    }

    fn make_view(&self) {
        watch_clicks();
        unsafe {
            let cfg: *mut Object = msg_send![class!(WKWebViewConfiguration), new];
            // Popups and window.open work like in Safari; media plays without a tap.
            let prefs: *mut Object = msg_send![cfg, preferences];
            let _: () = msg_send![prefs, setJavaScriptCanOpenWindowsAutomatically: true];
            let _: () = msg_send![cfg, setMediaTypesRequiringUserActionForPlayback: 0u64];
            let _: () = msg_send![prefs, setValue: yes_number() forKey: ns_string("developerExtrasEnabled")];
            // Back where you were after a nap: the page scrolls to the spot saved before it slept.
            let ucc: *mut Object = msg_send![cfg, userContentController];
            // What you typed yourself (not what the site filled in): a page holding it stays awake.
            let typed = ns_string("addEventListener('input',e=>{if(e.isTrusted&&e.target){(window.__velvetTyped=window.__velvetTyped||new Set()).add(e.target)}},true)");
            let ts: *mut Object = msg_send![class!(WKUserScript), alloc];
            let ts: *mut Object = msg_send![ts, initWithSource: typed injectionTime: 0i64 forMainFrameOnly: false];
            let _: () = msg_send![ucc, addUserScript: ts];
            let src = ns_string("try{const k='__velvetY:'+location.href;const y=localStorage.getItem(k);if(y!==null){localStorage.removeItem(k);history.scrollRestoration='manual';let you=false;['wheel','touchstart','keydown','mousedown'].forEach(t=>addEventListener(t,()=>{you=true},{once:true,passive:true}));const go=()=>{if(!you&&Math.abs(scrollY-y)>40)scrollTo(0,+y)};[0,300,800,1500,2500,4000].forEach(t=>setTimeout(go,t));addEventListener('load',()=>[0,400,1200].forEach(t=>setTimeout(go,t)));}}catch(e){}");
            let us: *mut Object = msg_send![class!(WKUserScript), alloc];
            // WKUserScriptInjectionTimeAtDocumentEnd = 1, main frame only.
            let us: *mut Object = msg_send![us, initWithSource: src injectionTime: 1i64 forMainFrameOnly: true];
            let _: () = msg_send![ucc, addUserScript: us];
            let rules = BLOCKER.load(std::sync::atomic::Ordering::Acquire);
            if !rules.is_null() {
                let _: () = msg_send![ucc, addContentRuleList: rules];
                self.blocker_on.set(true);
            }
            let zero = Rect { x: 0., y: 0., w: 10., h: 10. };
            let wv: *mut Object = msg_send![class!(WKWebView), alloc];
            let wv: *mut Object = msg_send![wv, initWithFrame: zero configuration: cfg];
            let _: () = msg_send![wv, setUIDelegate: ui_delegate()];
            let _: () = msg_send![wv, setNavigationDelegate: nav_delegate()];
            let _: () = msg_send![wv, setWantsLayer: true];
            // Sites see plain Safari (some refuse an unknown WebKit), and Web Inspector opens on it.
            let _: () = msg_send![wv, setCustomUserAgent: ns_string(SAFARI_UA)];
            let _: () = msg_send![wv, setInspectable: true];
            let _: () = msg_send![wv, setAllowsBackForwardNavigationGestures: true];
            let _: () = msg_send![wv, setAllowsMagnification: true];
            round_corners(wv);
            let _: () = msg_send![wv, setHidden: true];
            let _: () = msg_send![self.parent, addSubview: wv positioned: 1i64 relativeTo: self.gpui_view];
            self.view.set(wv);
            self.shown.set(None);
            self.holes.borrow_mut().clear();
        }
    }

    pub fn asleep(&self) -> bool {
        self.view.get().is_null()
    }

    /// Hands the page's memory back: remembers where it was, closes it.
    pub fn sleep(&self) {
        if self.asleep() {
            return;
        }
        let (u, t) = (self.url(), self.title());
        if !u.is_empty() {
            *self.saved_url.borrow_mut() = u;
        }
        *self.saved_title.borrow_mut() = t;
        unsafe {
            let v = self.view.replace(std::ptr::null_mut());
            let _: () = msg_send![v, removeFromSuperview];
            let _: () = msg_send![v, release];
        }
        self.shown.set(None);
    }

    /// Opens the page again where it was.
    pub fn wake(&self) {
        if !self.asleep() {
            return;
        }
        self.make_view();
        let u = self.saved_url.borrow().clone();
        self.load(&u);
    }

    /// Asks the page whether it's busy (sound, video, a form you're filling) and saves its scroll.
    /// Called while it's off screen; the answer comes back through `RESULTS`.
    fn ask_busy(&self) {
        let id = PROBE_BASE + NEXT_PROBE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.probe.set(id);
        self.run_js(id, "try{localStorage.setItem('__velvetY:'+location.href, String(Math.round(scrollY)));}catch(e){}\nconst media=[...document.querySelectorAll('video,audio')].some(m=>!m.paused&&!m.muted&&m.readyState>2);\nconst form=[...(window.__velvetTyped||[])].some(e=>e.isConnected&&((e.value||'').length>0||(e.isContentEditable&&e.innerText.trim().length>0)));\nconst edit=false;\nreturn (media||form||edit)?'keep':'ok'");
    }

    /// Called every couple of seconds: off screen 90 s (this Mac has 8 GB) (sooner when the Mac is short
    /// on memory) and not busy → sleep. Also turns the blocker on once it's compiled.
    pub fn tick(&self, pressure: bool) {
        if self.asleep() {
            return;
        }
        if !self.blocker_on.get() {
            let rules = BLOCKER.load(std::sync::atomic::Ordering::Acquire);
            if !rules.is_null() {
                unsafe {
                    let cfg: *mut Object = msg_send![self.view.get(), configuration];
                    let ucc: *mut Object = msg_send![cfg, userContentController];
                    let _: () = msg_send![ucc, addContentRuleList: rules];
                }
                self.blocker_on.set(true);
            }
        }
        let id = self.probe.get();
        if id != 0 {
            if let Some(r) = take_result(id) {
                self.probe.set(0);
                self.keep.set(r.as_deref() == Ok("keep"));
                self.answered.set(Some(Instant::now()));
            }
        }
        let Some(since) = self.hidden_at.get() else { return };
        let wait = if pressure { Duration::from_secs(20) } else { sleep_after() };
        let fresh = self.answered.get().is_some_and(|t| t.elapsed() < Duration::from_secs(15));
        // Ask a little before it's due (and again now and then while it's busy).
        if since.elapsed() + Duration::from_secs(8) >= wait && self.probe.get() == 0 && !fresh && !self.loading() {
            self.ask_busy();
        }
        if since.elapsed() >= wait && fresh && !self.keep.get() {
            self.sleep();
        }
    }

    pub fn load(&self, url: &str) {
        *self.saved_url.borrow_mut() = url.to_string();
        if self.asleep() {
            return self.wake();
        }
        unsafe {
            let u: *mut Object = msg_send![class!(NSURL), URLWithString: ns_string(url)];
            if u.is_null() {
                return;
            }
            let req: *mut Object = msg_send![class!(NSURLRequest), requestWithURL: u];
            let _: *mut Object = msg_send![self.view.get(), loadRequest: req];
        }
        keep_focus();
    }

    pub fn title(&self) -> String {
        if self.asleep() {
            return self.saved_title.borrow().clone();
        }
        unsafe { rust_string(msg_send![self.view.get(), title]) }
    }

    pub fn url(&self) -> String {
        if self.asleep() {
            return self.saved_url.borrow().clone();
        }
        unsafe {
            let u: *mut Object = msg_send![self.view.get(), URL];
            if u.is_null() { self.saved_url.borrow().clone() } else { rust_string(msg_send![u, absoluteString]) }
        }
    }

    pub fn back(&self) {
        unsafe { let _: *mut Object = msg_send![self.view.get(), goBack]; }
        keep_focus();
    }

    pub fn reload(&self) {
        if self.asleep() {
            return self.wake();
        }
        unsafe { let _: *mut Object = msg_send![self.view.get(), reload]; }
        keep_focus();
    }

    /// Puts the page over `b` (window coords), or hides it.
    pub fn place(&self, window: &Window, b: Option<Bounds<Pixels>>) {
        let key = b.map(|b| (f32::from(b.origin.x) as i32, f32::from(b.origin.y) as i32, f32::from(b.size.width) as i32, f32::from(b.size.height) as i32));
        match key {
            Some(_) => {
                self.hidden_at.set(None);
                self.keep.set(false);
                self.answered.set(None);
                self.wake();
            }
            None if self.hidden_at.get().is_none() => self.hidden_at.set(Some(Instant::now())),
            None => {}
        }
        if self.shown.get() == key {
            return;
        }
        self.shown.set(key);
        // The page moved: its holes are re-cut from scratch.
        if !self.holes.borrow().is_empty() {
            self.holes.borrow_mut().clear();
            self.holes.borrow_mut().push((-1, -1, -1, -1));
        }
        let Some(view) = (match HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) {
            Some(RawWindowHandle::AppKit(h)) => Some(h.ns_view.as_ptr() as *mut Object),
            _ => None,
        }) else { return };
        unsafe {
            match key {
                None => {
                    let _: () = msg_send![self.view.get(), setHidden: true];
                }
                Some((x, y, w, h)) => {
                    let win: *mut Object = msg_send![view, window];
                    let frame: Rect = msg_send![win, frame];
                    let r = Rect { x: x as f64, y: frame.h - (y + h) as f64, w: w as f64, h: h as f64 };
                    let _: () = msg_send![self.view.get(), setFrame: r];
                    // WebKit may swap its layer on a resize: round it again every time it moves.
                    round_corners(self.view.get());
                    let _: () = msg_send![self.view.get(), setHidden: false];
                    keep_focus();
                }
            }
        }
    }
}

/// The page's corner radius: matches the pane card around it.
const PAGE_R: f64 = 12.0;

/// Real rounded corners on the native page (it's drawn over everything, nothing else clips it).
unsafe fn round_corners(v: *mut Object) {
    if v.is_null() {
        return;
    }
    unsafe {
        let _: () = msg_send![v, setWantsLayer: true];
        let layer: *mut Object = msg_send![v, layer];
        if layer.is_null() {
            return;
        }
        let _: () = msg_send![layer, setCornerRadius: PAGE_R];
        let _: () = msg_send![layer, setMasksToBounds: true];
        // Continuous (squircle) corners, like the rest of macOS.
        let _: () = msg_send![layer, setCornerCurve: ns_string("continuous")];
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPathCreateMutable() -> *mut std::ffi::c_void;
    fn CGPathAddRect(path: *mut std::ffi::c_void, m: *const std::ffi::c_void, r: Rect);
    fn CGPathAddRoundedRect(path: *mut std::ffi::c_void, m: *const std::ffi::c_void, r: Rect, w: f64, h: f64);
    fn CGPathRelease(path: *mut std::ffi::c_void);
}

impl WebView {
    /// The page is a native view, drawn over everything Velvet paints. Whatever floats over
    /// it (a terminal card in browser mode) gets a hole cut in the page so it shows on top.
    /// The spots (window points, top-left origin) where the mouse reaches Velvet through any page.
    pub fn set_grabs(window: &Window, grabs: &[Bounds<Pixels>]) {
        let Some(root) = (match HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) {
            Some(RawWindowHandle::AppKit(h)) => Some(h.ns_view.as_ptr() as *mut Object),
            _ => None,
        }) else { return };
        unsafe {
            let win: *mut Object = msg_send![root, window];
            if win.is_null() {
                return;
            }
            let frame: Rect = msg_send![win, frame];
            if let Ok(mut g) = GRABS.lock() {
                *g = grabs.iter().map(|b| {
                    let (x, y, w, h) = (f32::from(b.origin.x) as f64, f32::from(b.origin.y) as f64, f32::from(b.size.width) as f64, f32::from(b.size.height) as f64);
                    Rect { x, y: frame.h - (y + h), w, h }
                }).collect();
            }
        }
    }

    pub fn set_holes(&self, window: &Window, holes: &[(Bounds<Pixels>, f32)]) {
        let key: Vec<(i32, i32, i32, i32)> = holes.iter().map(|(b, _)| (f32::from(b.origin.x) as i32, f32::from(b.origin.y) as i32, f32::from(b.size.width) as i32, f32::from(b.size.height) as i32)).collect();
        let v = self.view.get();
        if v.is_null() || (*self.holes.borrow() == key && !key.is_empty()) || (key.is_empty() && self.holes.borrow().is_empty()) {
            return;
        }
        *self.holes.borrow_mut() = key;
        let Some(root) = (match HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) {
            Some(RawWindowHandle::AppKit(h)) => Some(h.ns_view.as_ptr() as *mut Object),
            _ => None,
        }) else { return };
        unsafe {
            let layer: *mut Object = msg_send![v, layer];
            if layer.is_null() {
                return;
            }
            let win: *mut Object = msg_send![root, window];
            let frame: Rect = msg_send![win, frame];
            if let Ok(mut all) = HOLES.lock() {
                all.retain(|e| e.0 != v as usize);
                if !holes.is_empty() {
                    let rs = holes.iter().map(|(b, _)| {
                        let (x, y, w, h) = (f32::from(b.origin.x) as f64, f32::from(b.origin.y) as f64, f32::from(b.size.width) as f64, f32::from(b.size.height) as f64);
                        Rect { x, y: frame.h - (y + h), w, h }
                    }).collect();
                    all.push((v as usize, rs));
                }
            }
            if holes.is_empty() {
                let nil: *mut Object = std::ptr::null_mut();
                let _: () = msg_send![layer, setMask: nil];
                return;
            }
            let bounds: Rect = msg_send![v, bounds];
            let path = CGPathCreateMutable();
            // The mask keeps the page's own rounded corners (a plain rect would square them off).
            let pr = PAGE_R.min(bounds.w / 2.0).min(bounds.h / 2.0);
            CGPathAddRoundedRect(path, std::ptr::null(), bounds, pr, pr);
            let nil: *mut Object = std::ptr::null_mut();
            for (b, r) in holes {
                let (x, y, w, h) = (f32::from(b.origin.x) as f64, f32::from(b.origin.y) as f64, f32::from(b.size.width) as f64, f32::from(b.size.height) as f64);
                let in_win = Rect { x, y: frame.h - (y + h), w, h };
                let local: Rect = msg_send![v, convertRect: in_win fromView: nil];
                let r = (*r as f64).min(local.w / 2.0).min(local.h / 2.0);
                CGPathAddRoundedRect(path, std::ptr::null(), local, r, r);
            }
            let shape: *mut Object = msg_send![class!(CAShapeLayer), layer];
            let _: () = msg_send![shape, setFrame: bounds];
            let _: () = msg_send![shape, setPath: path];
            let _: () = msg_send![shape, setFillRule: ns_string("even-odd")];
            let _: () = msg_send![layer, setMask: shape];
            CGPathRelease(path);
        }
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        if self.asleep() {
            return;
        }
        unsafe {
            let _: () = msg_send![self.view.get(), removeFromSuperview];
            let _: () = msg_send![self.view.get(), release];
        }
    }
}

// ---------- downloads (Safari style: into ~/Downloads, listed in the toolbar's download button) ----------

/// One file the browser saved (or is saving).
#[derive(Clone)]
pub struct Download {
    pub name: String,
    pub path: String,
    /// Bytes so far and the total (0: unknown yet).
    pub got: i64,
    pub total: i64,
    pub done: bool,
    pub failed: bool,
    /// The live WKDownload while it runs (retained), 0 once it's over.
    obj: usize,
}

impl Download {
    pub fn fraction(&self) -> f32 {
        if self.done {
            1.0
        } else if self.total > 0 {
            (self.got as f32 / self.total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

static DOWNLOADS: std::sync::Mutex<Vec<Download>> = std::sync::Mutex::new(vec![]);
/// Bumps whenever the list changes (a new one, one finished): the toolbar repaints.
static DL_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn dl_bump() {
    DL_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Changes every time the list does (and while something is downloading, on every call).
pub fn downloads_gen() -> u64 {
    let g = DL_GEN.load(std::sync::atomic::Ordering::Relaxed);
    if downloading() { g.wrapping_add(progress_sig()) } else { g }
}

fn progress_sig() -> u64 {
    downloads().iter().filter(|d| !d.done && !d.failed).map(|d| d.got as u64).sum()
}

pub fn downloading() -> bool {
    DOWNLOADS.lock().map(|l| l.iter().any(|d| !d.done && !d.failed)).unwrap_or(false)
}

/// Every download, newest first, with fresh progress for the running ones (main thread).
pub fn downloads() -> Vec<Download> {
    let Ok(mut l) = DOWNLOADS.lock() else { return vec![] };
    for d in l.iter_mut() {
        if d.obj != 0 && !d.done && !d.failed {
            unsafe {
                let p: *mut Object = msg_send![d.obj as *mut Object, progress];
                if !p.is_null() {
                    d.got = msg_send![p, completedUnitCount];
                    d.total = msg_send![p, totalUnitCount];
                }
            }
        }
    }
    l.iter().rev().cloned().collect()
}

/// Shows the file in the Finder (the download's own row: clicking opens it there).
pub fn reveal_download(newest_first: usize) {
    let list = downloads();
    let Some(d) = list.get(newest_first) else { return };
    if d.path.is_empty() {
        return;
    }
    let _ = std::process::Command::new("open").arg("-R").arg(&d.path).spawn();
}

/// Forgets the finished ones (the files stay in ~/Downloads).
pub fn clear_downloads() {
    if let Ok(mut l) = DOWNLOADS.lock() {
        l.retain(|d| !d.done && !d.failed);
    }
    dl_bump();
}

fn dl_find(obj: *mut Object) -> Option<usize> {
    DOWNLOADS.lock().ok()?.iter().position(|d| d.obj == obj as usize)
}

fn dl_end(obj: *mut Object, failed: bool) {
    if let Ok(mut l) = DOWNLOADS.lock() {
        if let Some(d) = l.iter_mut().find(|d| d.obj == obj as usize) {
            unsafe {
                let p: *mut Object = msg_send![obj, progress];
                if !p.is_null() {
                    d.got = msg_send![p, completedUnitCount];
                    let t: i64 = msg_send![p, totalUnitCount];
                    if t > 0 {
                        d.total = t;
                    }
                }
            }
            if !failed && d.total <= 0 {
                d.total = std::fs::metadata(&d.path).map(|m| m.len() as i64).unwrap_or(d.got);
            }
            if !failed {
                d.got = d.total.max(d.got);
            }
            d.done = !failed;
            d.failed = failed;
            d.obj = 0;
            unsafe {
                let _: () = msg_send![obj, release];
            }
        }
    }
    dl_bump();
}

/// "photo.png" → ~/Downloads/photo.png, or "photo 2.png" if that's taken (as Safari does).
fn free_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::var("HOME").map(std::path::PathBuf::from).unwrap_or_default().join("Downloads");
    let _ = std::fs::create_dir_all(&dir);
    let clean: String = name.chars().map(|c| if c == '/' || c == ':' { '-' } else { c }).collect();
    let clean = if clean.trim().is_empty() { "download".to_string() } else { clean };
    let first = dir.join(&clean);
    let taken = |p: &std::path::Path| p.exists() || DOWNLOADS.lock().map(|l| l.iter().any(|d| std::path::Path::new(&d.path) == p)).unwrap_or(false);
    if !taken(&first) {
        return first;
    }
    let p = std::path::Path::new(&clean);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(clean.clone());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 2..1000 {
        let c = dir.join(format!("{stem} {n}{ext}"));
        if !taken(&c) {
            return c;
        }
    }
    first
}

/// WKDownloadDelegate: where to save it.
extern "C" fn dl_destination(_this: &Object, _sel: objc::runtime::Sel, dl: *mut Object, _resp: *mut Object, name: *mut Object, done: *mut Object) {
    let done = done as *mut Block;
    unsafe {
        let name = rust_string(name);
        let path = free_path(&name);
        let shown = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
        let p = path.to_string_lossy().into_owned();
        if let Ok(mut l) = DOWNLOADS.lock() {
            if let Some(d) = l.iter_mut().find(|d| d.obj == dl as usize) {
                d.name = shown;
                d.path = p.clone();
            }
        }
        dl_bump();
        let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(&p)];
        let call: extern "C" fn(*mut Block, *mut Object) = std::mem::transmute((*done).invoke);
        call(done, url);
    }
}

extern "C" fn dl_finished(_this: &Object, _sel: objc::runtime::Sel, dl: *mut Object) {
    dl_end(dl, false);
}

extern "C" fn dl_failed(_this: &Object, _sel: objc::runtime::Sel, dl: *mut Object, _err: *mut Object, _resume: *mut Object) {
    dl_end(dl, true);
}

fn download_delegate() -> *mut Object {
    static D: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = D.load(std::sync::atomic::Ordering::Acquire);
    if d != 0 {
        return d as *mut Object;
    }
    unsafe {
        let mut decl = objc::declare::ClassDecl::new("VelvetDownload", class!(NSObject)).expect("VelvetDownload");
        decl.add_method(sel!(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:), dl_destination as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object, *mut Object));
        decl.add_method(sel!(downloadDidFinish:), dl_finished as extern "C" fn(&Object, objc::runtime::Sel, *mut Object));
        decl.add_method(sel!(download:didFailWithError:resumeData:), dl_failed as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object));
        let cls = decl.register();
        let o: *mut Object = msg_send![cls, new];
        D.store(o as usize, std::sync::atomic::Ordering::Release);
        o
    }
}

/// A navigation turned into a download: keep it (retained) and take its events.
fn dl_start(dl: *mut Object) {
    if dl.is_null() || dl_find(dl).is_some() {
        return;
    }
    unsafe {
        let _: *mut Object = msg_send![dl, retain];
        let _: () = msg_send![dl, setDelegate: download_delegate()];
        let req: *mut Object = msg_send![dl, originalRequest];
        let url: *mut Object = if req.is_null() { std::ptr::null_mut() } else { msg_send![req, URL] };
        let last: *mut Object = if url.is_null() { std::ptr::null_mut() } else { msg_send![url, lastPathComponent] };
        let name = rust_string(last);
        if let Ok(mut l) = DOWNLOADS.lock() {
            l.push(Download { name: if name.is_empty() || name == "/" { "download".into() } else { name }, path: String::new(), got: 0, total: 0, done: false, failed: false, obj: dl as usize });
        }
    }
    dl_bump();
}

/// A link with `download`, or one Safari would save: WKNavigationActionPolicyDownload (2).
extern "C" fn nav_action(_this: &Object, _sel: objc::runtime::Sel, _wv: *mut Object, action: *mut Object, done: *mut Object) {
    let done = done as *mut Block;
    unsafe {
        let dl: bool = msg_send![action, shouldPerformDownload];
        let call: extern "C" fn(*mut Block, i64) = std::mem::transmute((*done).invoke);
        call(done, if dl { 2 } else { 1 });
    }
}

/// A response the page can't show (a zip, a dmg) or sent as an attachment: download it (2).
extern "C" fn nav_response(_this: &Object, _sel: objc::runtime::Sel, _wv: *mut Object, nresp: *mut Object, done: *mut Object) {
    let done = done as *mut Block;
    unsafe {
        let main: bool = msg_send![nresp, isForMainFrame];
        let show: bool = msg_send![nresp, canShowMIMEType];
        let resp: *mut Object = msg_send![nresp, response];
        let mut attach = false;
        let is_http: bool = !resp.is_null() && msg_send![resp, isKindOfClass: class!(NSHTTPURLResponse)];
        if is_http {
            let v: *mut Object = msg_send![resp, valueForHTTPHeaderField: ns_string("Content-Disposition")];
            attach = rust_string(v).trim_start().to_ascii_lowercase().starts_with("attachment");
        }
        let call: extern "C" fn(*mut Block, i64) = std::mem::transmute((*done).invoke);
        call(done, if (main && !show) || attach { 2 } else { 1 });
    }
}

extern "C" fn nav_became(_this: &Object, _sel: objc::runtime::Sel, _wv: *mut Object, _what: *mut Object, dl: *mut Object) {
    dl_start(dl);
}

/// The one navigation delegate every page shares (only downloads go through it).
fn nav_delegate() -> *mut Object {
    static D: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = D.load(std::sync::atomic::Ordering::Acquire);
    if d != 0 {
        return d as *mut Object;
    }
    unsafe {
        let mut decl = objc::declare::ClassDecl::new("VelvetWebNav", class!(NSObject)).expect("VelvetWebNav");
        decl.add_method(sel!(webView:decidePolicyForNavigationAction:decisionHandler:), nav_action as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object));
        decl.add_method(sel!(webView:decidePolicyForNavigationResponse:decisionHandler:), nav_response as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object));
        decl.add_method(sel!(webView:navigationAction:didBecomeDownload:), nav_became as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object));
        decl.add_method(sel!(webView:navigationResponse:didBecomeDownload:), nav_became as extern "C" fn(&Object, objc::runtime::Sel, *mut Object, *mut Object, *mut Object));
        let cls = decl.register();
        let o: *mut Object = msg_send![cls, new];
        D.store(o as usize, std::sync::atomic::Ordering::Release);
        o
    }
}
