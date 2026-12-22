//! Real macOS glass behind the sidebar: NSGlassEffectView (Liquid Glass, macOS 26+),
//! falling back to NSVisualEffectView. It sits under GPUI's view, and GPUI paints
//! black everywhere except the sidebar hole, so the glass only shows there.

use std::cell::Cell;

use gpui::{Bounds, Pixels, Window};
use objc::{class, msg_send, runtime::{Class, Object}, sel, sel_impl};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect { x: f64, y: f64, w: f64, h: f64 }

thread_local! {
    static GLASS: [Cell<*mut Object>; 8] = const { [const { Cell::new(std::ptr::null_mut()) }; 8] };
}

fn ns_view(window: &Window) -> Option<*mut Object> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::AppKit(h) => Some(h.ns_view.as_ptr() as *mut Object),
        _ => None,
    }
}

/// Places (creating once) the glass under the given bounds. `visible=false` hides it.
pub fn place(window: &Window, slot: usize, b: Bounds<Pixels>, radius: f32, alpha: f32) {
    let visible = alpha > 0.001;
    let Some(view) = ns_view(window) else { return };
    unsafe {
        let mut glass = GLASS.with(|g| g[slot].get());
        if glass.is_null() {
            if !visible {
                return;
            }
            glass = create(view, radius, match slot { 1 => 0.7, 7 => 0.40, _ => 0.62 }, slot == 7);
            if glass.is_null() {
                return;
            }
            GLASS.with(|g| g[slot].set(glass));
        }
        let win: *mut Object = msg_send![view, window];
        let frame: Rect = msg_send![win, frame];
        let r = Rect {
            x: f32::from(b.origin.x) as f64,
            y: frame.h - (f32::from(b.origin.y) + f32::from(b.size.height)) as f64,
            w: f32::from(b.size.width) as f64,
            h: f32::from(b.size.height) as f64,
        };
        let _: () = msg_send![glass, setFrame: r];
        let _: () = msg_send![glass, setHidden: !visible];
        let _: () = msg_send![glass, setAlphaValue: alpha.clamp(0.0, 1.0) as f64];
    }
}

unsafe fn create(view: *mut Object, radius: f32, tint_alpha: f64, at_back: bool) -> *mut Object {
    always_active();
    unsafe {
        let win: *mut Object = msg_send![view, window];
        let _: () = msg_send![win, setOpaque: false];
        // Dark appearance: native glass renders its dark variant, so white text reads on any wallpaper.
        let name: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"NSAppearanceNameDarkAqua".as_ptr()];
        let dark: *mut Object = msg_send![class!(NSAppearance), appearanceNamed: name];
        let _: () = msg_send![win, setAppearance: dark];
        let clear: *mut Object = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![win, setBackgroundColor: clear];
        let superview: *mut Object = msg_send![view, superview];
        if superview.is_null() {
            return std::ptr::null_mut();
        }
        let zero = Rect { x: 0., y: 0., w: 10., h: 10. };
        let glass: *mut Object = if let Some(cls) = Class::get("NSGlassEffectView") {
            let g: *mut Object = msg_send![cls, alloc];
            let g: *mut Object = msg_send![g, initWithFrame: zero];
            let _: () = msg_send![g, setCornerRadius: radius as f64];
            let tint: *mut Object = msg_send![class!(NSColor), colorWithCalibratedRed: 0.045f64 green: 0.032f64 blue: 0.028f64 alpha: tint_alpha];
            let _: () = msg_send![g, setTintColor: tint];
            g
        } else {
            let cls = class!(NSVisualEffectView);
            let g: *mut Object = msg_send![cls, alloc];
            let g: *mut Object = msg_send![g, initWithFrame: zero];
            let _: () = msg_send![g, setMaterial: 13i64]; // hudWindow
            let _: () = msg_send![g, setBlendingMode: 0i64]; // behindWindow
            let _: () = msg_send![g, setState: 1i64]; // active
            let _: () = msg_send![g, setWantsLayer: true];
            let layer: *mut Object = msg_send![g, layer];
            let _: () = msg_send![layer, setCornerRadius: radius as f64];
            let _: () = msg_send![layer, setMasksToBounds: true];
            g
        };
        // NSWindowBelow = -1: under GPUI's content view, inside the window frame view.
        // The window-wide one goes under everything else (the sidebar's glass included).
        let rel: *mut Object = if at_back { std::ptr::null_mut() } else { view };
        let _: () = msg_send![superview, addSubview: glass positioned: -1i64 relativeTo: rel];
        glass
    }
}

// ---------- child windows (pills, dock, menus) ----------

thread_local! {
    static CHILD: [Cell<*mut Object>; crate::overlay::SLOTS] = const { [const { Cell::new(std::ptr::null_mut()) }; crate::overlay::SLOTS] };
    static ATTACHED: [Cell<bool>; crate::overlay::SLOTS] = const { [const { Cell::new(false) }; crate::overlay::SLOTS] };
    static LAST: [Cell<(f64, f64, f64, f64, f32)>; crate::overlay::SLOTS] = const { [const { Cell::new((0., 0., 0., 0., -1.)) }; crate::overlay::SLOTS] };
}

unsafe fn dark(win: *mut Object) {
    unsafe {
        let name: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"NSAppearanceNameDarkAqua".as_ptr()];
        let dark: *mut Object = msg_send![class!(NSAppearance), appearanceNamed: name];
        let _: () = msg_send![win, setAppearance: dark];
    }
}

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn class_replaceMethod(cls: *const Class, name: objc::runtime::Sel, imp: extern "C" fn(*mut Object, objc::runtime::Sel) -> bool, types: *const std::ffi::c_char) -> *const std::ffi::c_void;
}

extern "C" fn never(_: *mut Object, _: objc::runtime::Sel) -> bool {
    false
}

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    #[link_name = "class_replaceMethod"]
    fn replace_void(cls: *const Class, name: objc::runtime::Sel, imp: extern "C" fn(*mut Object, objc::runtime::Sel), types: *const std::ffi::c_char) -> *const std::ffi::c_void;
    #[link_name = "class_replaceMethod"]
    fn replace_get(cls: *const Class, name: objc::runtime::Sel, imp: extern "C" fn(*mut Object, objc::runtime::Sel) -> i64, types: *const std::ffi::c_char) -> *const std::ffi::c_void;
    #[link_name = "class_replaceMethod"]
    fn replace_set(cls: *const Class, name: objc::runtime::Sel, imp: extern "C" fn(*mut Object, objc::runtime::Sel, i64), types: *const std::ffi::c_char) -> *const std::ffi::c_void;
}

extern "C" fn ignore_key(_: *mut Object, _: objc::runtime::Sel) {}
extern "C" fn not_subdued(_: *mut Object, _: objc::runtime::Sel) -> i64 { 0 }
extern "C" fn ignore_subdued(_: *mut Object, _: objc::runtime::Sel, _: i64) {}

thread_local! { static ALWAYS_ACTIVE: Cell<bool> = const { Cell::new(false) }; }

/// Native glass dims itself ("subdued") whenever its window isn't key, so the sidebar, pills
/// and dock looked like they belonged to another app while you worked elsewhere.
/// Velvet's glass is chrome of one window: it always renders in its active look.
fn always_active() {
    if ALWAYS_ACTIVE.with(|a| a.replace(true)) {
        return;
    }
    let Some(cls) = Class::get("NSGlassEffectView") else { return };
    unsafe {
        replace_void(cls, sel!(_windowChangedKeyState), ignore_key, c"v@:".as_ptr());
        replace_get(cls, sel!(_subduedState), not_subdued, c"q@:".as_ptr());
        replace_set(cls, sel!(set_subduedState:), ignore_subdued, c"v@:q".as_ptr());
    }
}

/// Turns an overlay's GPUI window into a clear panel with Liquid Glass filling it.
pub fn adopt_child(window: &Window, slot: usize, radius: f32) {
    always_active();
    let Some(view) = ns_view(window) else { return };
    unsafe {
        let win: *mut Object = msg_send![view, window];
        let _: () = msg_send![win, setOpaque: false];
        let clear: *mut Object = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![win, setBackgroundColor: clear];
        let _: () = msg_send![win, setHasShadow: false];
        // Overlays never take focus: the main window stays key, so every piece of glass
        // keeps the same "active" look instead of the clicked one lighting up alone.
        let cls: *const Class = msg_send![win, class];
        class_replaceMethod(cls, sel!(canBecomeKeyWindow), never, c"B@:".as_ptr());
        class_replaceMethod(cls, sel!(canBecomeMainWindow), never, c"B@:".as_ptr());
        let _: () = msg_send![win, setLevel: 0i64];
        // GPUI makes pop-ups join every Space; these belong to the main window only, or the
        // pills and dock stay painted on the other desktops when you swipe away.
        let _: () = msg_send![win, setCollectionBehavior: 1u64 << 8]; // FullScreenAuxiliary
        // FullScreenAuxiliary: goes into the main window's full-screen Space with it, instead of
        // staying behind on the desktop. Stationary-free, ignores Cycle (⌘` never lands on it).
        let _: () = msg_send![win, setCollectionBehavior: (1u64 << 8) | (1u64 << 6)];
        let _: () = msg_send![win, setAlphaValue: 0.0f64];
        dark(win);
        let superview: *mut Object = msg_send![view, superview];
        if !superview.is_null() {
            let bounds: Rect = msg_send![superview, bounds];
            let glass: *mut Object = if let Some(cls) = Class::get("NSGlassEffectView") {
                let g: *mut Object = msg_send![cls, alloc];
                let g: *mut Object = msg_send![g, initWithFrame: bounds];
                let _: () = msg_send![g, setCornerRadius: radius as f64];
                // Same glass as the sidebar everywhere: regular style with its dark tint, so the
                // icons keep their contrast over a white page as much as over a dark wallpaper.
                let _: () = msg_send![g, setStyle: 0i64];
                let tint: *mut Object = msg_send![class!(NSColor), colorWithCalibratedRed: 0.045f64 green: 0.032f64 blue: 0.028f64 alpha: 0.62f64];
                let _: () = msg_send![g, setTintColor: tint];
                g
            } else {
                let g: *mut Object = msg_send![class!(NSVisualEffectView), alloc];
                let g: *mut Object = msg_send![g, initWithFrame: bounds];
                let _: () = msg_send![g, setMaterial: 13i64];
                let _: () = msg_send![g, setBlendingMode: 0i64];
                let _: () = msg_send![g, setState: 1i64];
                let _: () = msg_send![g, setWantsLayer: true];
                let layer: *mut Object = msg_send![g, layer];
                let _: () = msg_send![layer, setCornerRadius: radius as f64];
                let _: () = msg_send![layer, setMasksToBounds: true];
                g
            };
            let _: () = msg_send![glass, setAutoresizingMask: 18u64]; // width | height
            let _: () = msg_send![superview, addSubview: glass positioned: -1i64 relativeTo: view];
        }
        CHILD.with(|c| c[slot].set(win));
    }
}

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    static _dispatch_main_q: std::ffi::c_void;
    fn dispatch_async_f(queue: *const std::ffi::c_void, context: *mut std::ffi::c_void, work: extern "C" fn(*mut std::ffi::c_void));
}

thread_local! {
    static MAIN_WIN: Cell<*mut Object> = const { Cell::new(std::ptr::null_mut()) };
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

/// Centres the traffic lights on the toolbar (`h` pt tall from the top, first one at `x`):
/// the native title bar is grown to the toolbar's height and the buttons sit in its middle,
/// like Safari's. Cheap when nothing changed, so it runs every frame (AppKit moves them back
/// on resize and full screen).
pub fn center_traffic_lights(h: f64, x: f64) {
    let mwin = MAIN_WIN.with(|m| m.get());
    if mwin.is_null() {
        return;
    }
    unsafe {
        let close: *mut Object = msg_send![mwin, standardWindowButton: 0i64];
        if close.is_null() {
            return;
        }
        let bar: *mut Object = msg_send![close, superview];
        let container: *mut Object = if bar.is_null() { std::ptr::null_mut() } else { msg_send![bar, superview] };
        if container.is_null() {
            return;
        }
        let parent: *mut Object = msg_send![container, superview];
        if parent.is_null() {
            return;
        }
        let pb: Rect = msg_send![parent, bounds];
        let want = Rect { x: 0.0, y: pb.h - h, w: pb.w, h };
        let cf: Rect = msg_send![container, frame];
        if (cf.h - h).abs() > 0.5 || (cf.y - want.y).abs() > 0.5 || (cf.w - want.w).abs() > 0.5 {
            let _: () = msg_send![container, setFrame: want];
        }
        let bb: Rect = msg_send![bar, frame];
        if (bb.h - h).abs() > 0.5 {
            let _: () = msg_send![bar, setFrame: Rect { x: 0.0, y: 0.0, w: pb.w, h }];
        }
        let mut bx = x;
        for kind in 0i64..3 {
            let b: *mut Object = msg_send![mwin, standardWindowButton: kind];
            if b.is_null() {
                continue;
            }
            let mut f: Rect = msg_send![b, frame];
            let y = ((h - f.h) / 2.0).round();
            if (f.y - y).abs() > 0.5 || (f.x - bx).abs() > 0.5 {
                f.x = bx;
                f.y = y;
                let _: () = msg_send![b, setFrame: f];
            }
            bx += f.w + 6.0;
        }
    }
}

/// Shows or hides the window's traffic lights (the toolbar hidden takes them along).
pub fn traffic_lights(show: bool) -> bool {
    let mwin = MAIN_WIN.with(|m| m.get());
    if mwin.is_null() {
        return false;
    }
    unsafe {
        for kind in 0i64..3 {
            let b: *mut Object = msg_send![mwin, standardWindowButton: kind];
            if !b.is_null() {
                let _: () = msg_send![b, setHidden: !show];
            }
        }
    }
    true
}

/// Asks for the overlays to be moved. The move happens on the next turn of the main
/// queue, outside GPUI's update, so the overlay windows can re-layout to their new size.
pub fn sync_children(main: &Window) {
    let Some(view) = ns_view(main) else { return };
    unsafe {
        let mwin: *mut Object = msg_send![view, window];
        MAIN_WIN.with(|m| m.set(mwin));
    }
    if !PENDING.with(|p| p.replace(true)) {
        unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), apply_children) };
    }
}

/// Re-places the overlays from the last frames, without waiting for a redraw: the main
/// window can move to another display or Space with nothing in it repainting, and the
/// pills and dock were left behind on the old screen.
pub fn resync() {
    if MAIN_WIN.with(|m| m.get()).is_null() {
        return;
    }
    if !PENDING.with(|p| p.replace(true)) {
        unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), apply_children) };
    }
}

extern "C" fn apply_children(_: *mut std::ffi::c_void) {
    PENDING.with(|p| p.set(false));
    let mwin = MAIN_WIN.with(|m| m.get());
    if mwin.is_null() {
        return;
    }
    let frames = crate::overlay::FRAMES.with(|f| *f.borrow());
    unsafe {
        let mf: Rect = msg_send![mwin, frame];
        for slot in 0..crate::overlay::SLOTS {
            let child = CHILD.with(|c| c[slot].get());
            if child.is_null() {
                continue;
            }
            // AppKit can drop the child link (Spaces, display changes): put it back, and
            // force a move so it lands on the main window again.
            let parent: *mut Object = msg_send![child, parentWindow];
            // Hidden: off the screen for real (not just alpha 0), so macOS marks it occluded and
            // gpui stops its 120 Hz display link. Nine links woke the main thread ~1000×/s.
            if frames[slot].is_none() {
                if ATTACHED.with(|a| a[slot].get()) || !parent.is_null() {
                    if !parent.is_null() {
                        let _: () = msg_send![parent, removeChildWindow: child];
                    }
                    let _: () = msg_send![child, orderOut: std::ptr::null::<Object>()];
                    ATTACHED.with(|a| a[slot].set(false));
                    LAST.with(|l| l[slot].set((0., 0., 0., 0., -1.)));
                }
                continue;
            }
            if parent != mwin {
                let _: () = msg_send![mwin, addChildWindow: child ordered: 1i64]; // NSWindowAbove
                ATTACHED.with(|a| a[slot].set(true));
                LAST.with(|l| l[slot].set((0., 0., 0., 0., -1.)));
            }
            let (r, alpha) = match frames[slot] {
                Some((b, a)) => (
                    Rect {
                        x: mf.x + f32::from(b.origin.x) as f64,
                        y: mf.y + mf.h - (f32::from(b.origin.y) + f32::from(b.size.height)) as f64,
                        w: f32::from(b.size.width) as f64,
                        h: f32::from(b.size.height) as f64,
                    },
                    a,
                ),
                None => (Rect { x: mf.x, y: mf.y, w: 10., h: 10. }, 0.0),
            };
            let key = (r.x, r.y, r.w, r.h, alpha);
            if LAST.with(|l| l[slot].get()) == key {
                continue;
            }
            LAST.with(|l| l[slot].set(key));
            let _: () = msg_send![child, setFrame: r display: true];
            let _: () = msg_send![child, setAlphaValue: alpha.clamp(0.0, 1.0) as f64];
            let _: () = msg_send![child, setIgnoresMouseEvents: alpha < 0.05];
        }
    }
}

thread_local! {
    /// Per overlay slot: is the screen behind it light? Kept with some hysteresis.
    static LIGHT: [Cell<bool>; crate::overlay::SLOTS] = const { [const { Cell::new(false) }; crate::overlay::SLOTS] };
}

thread_local! { static SAMPLED: Cell<Option<std::time::Instant>> = const { Cell::new(None) }; }

pub fn is_light(slot: usize) -> bool {
    LIGHT.with(|l| l.get(slot).is_some_and(|c| c.get()))
}

type CreateImage = unsafe extern "C" fn(Rect, u32, u32, u32) -> *mut std::ffi::c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageGetWidth(i: *mut std::ffi::c_void) -> usize;
    fn CGImageGetHeight(i: *mut std::ffi::c_void) -> usize;
    fn CGImageGetBytesPerRow(i: *mut std::ffi::c_void) -> usize;
    fn CGImageGetBitsPerPixel(i: *mut std::ffi::c_void) -> usize;
    fn CGImageGetDataProvider(i: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGDataProviderCopyData(p: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGImageRelease(i: *mut std::ffi::c_void);
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataGetBytePtr(d: *mut std::ffi::c_void) -> *const u8;
    fn CFDataGetLength(d: *mut std::ffi::c_void) -> isize;
    fn CFRelease(o: *mut std::ffi::c_void);
}

/// Average brightness (0–1) of what's on screen under `r` (global, top-left origin),
/// not counting Velvet's own window. None without Screen Recording permission.
unsafe fn brightness_below(r: Rect, below: u32) -> Option<f32> {
    let f = libc::dlsym(libc::RTLD_DEFAULT, c"CGWindowListCreateImage".as_ptr());
    if f.is_null() {
        return None;
    }
    let create: CreateImage = std::mem::transmute(f);
    // kCGWindowListOptionOnScreenBelowWindow, nominal resolution (cheap).
    let img = create(r, 1 << 2, below, 1 << 4);
    if img.is_null() {
        return None;
    }
    let (w, h, row, bpp) = (CGImageGetWidth(img), CGImageGetHeight(img), CGImageGetBytesPerRow(img), CGImageGetBitsPerPixel(img));
    let data = CGDataProviderCopyData(CGImageGetDataProvider(img));
    let mut out = None;
    if !data.is_null() && bpp == 32 && w > 0 && h > 0 {
        let len = CFDataGetLength(data) as usize;
        let p = std::slice::from_raw_parts(CFDataGetBytePtr(data), len);
        let (mut sum, mut n) = (0f32, 0f32);
        let step = (w / 12).max(1);
        for y in (0..h).step_by((h / 6).max(1)) {
            for x in (0..w).step_by(step) {
                let i = y * row + x * 4;
                if i + 2 < len {
                    // BGRA; perceived brightness.
                    sum += 0.0722 * p[i] as f32 + 0.7152 * p[i + 1] as f32 + 0.2126 * p[i + 2] as f32;
                    n += 1.0;
                }
            }
        }
        if n > 0.0 {
            out = Some(sum / n / 255.0);
        }
    }
    if !data.is_null() {
        CFRelease(data);
    }
    CGImageRelease(img);
    out
}

/// Looks behind the pills and the dock; true when any of them flipped light/dark.
pub fn sample_backdrop() -> bool {
    // A test copy is a fresh ad-hoc signature each build: macOS would ask it for Screen Recording every time.
    if std::env::var("VELVET_NO_SAMPLE").is_ok() {
        return false;
    }
    let mwin = MAIN_WIN.with(|m| m.get());
    if mwin.is_null() {
        return false;
    }
    // Screen captures are not free for the WindowServer: at most one look every 2 s,
    // and only while Velvet is actually on screen (not behind another app or on another Space).
    let due = SAMPLED.with(|t| {
        let now = std::time::Instant::now();
        let ok = t.get().is_none_or(|last| now.duration_since(last).as_millis() >= 2000);
        if ok {
            t.set(Some(now));
        }
        ok
    });
    if !due {
        return false;
    }
    unsafe {
        let occl: u64 = msg_send![mwin, occlusionState];
        let here: bool = msg_send![mwin, isOnActiveSpace];
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let active: bool = msg_send![app, isActive];
        if occl & 2 == 0 || !here || !active {
            return false;
        }
    }
    let frames = crate::overlay::FRAMES.with(|f| *f.borrow());
    let mut changed = false;
    unsafe {
        let mf: Rect = msg_send![mwin, frame];
        let num: i64 = msg_send![mwin, windowNumber];
        let screens: *mut Object = msg_send![class!(NSScreen), screens];
        let first: *mut Object = msg_send![screens, firstObject];
        if first.is_null() {
            return false;
        }
        let sf: Rect = msg_send![first, frame];
        for slot in 0..4 {
            let Some((b, a)) = frames[slot] else { continue };
            if a < 0.01 {
                continue;
            }
            let r = Rect {
                x: mf.x + f32::from(b.origin.x) as f64,
                y: sf.h - (mf.y + mf.h) + f32::from(b.origin.y) as f64,
                w: f32::from(b.size.width) as f64,
                h: f32::from(b.size.height) as f64,
            };
            let Some(lum) = brightness_below(r, num as u32) else { continue };
            let was = is_light(slot);
            let now = if was { lum > 0.48 } else { lum > 0.60 };
            if now != was {
                if std::env::var("VELVET_TEST_LOG").is_ok() {
                    eprintln!("backdrop slot {slot}: {lum:.2} -> {}", if now { "light" } else { "dark" });
                }
                LIGHT.with(|l| l[slot].set(now));
                changed = true;
            }
        }
    }
    changed
}

/// Where the mouse is on screen (points, y up), read straight from AppKit.
pub fn mouse_on_screen() -> (f64, f64) {
    #[repr(C)]
    struct P(f64, f64);
    unsafe {
        let p: P = msg_send![class!(NSEvent), mouseLocation];
        (p.0, p.1)
    }
}

/// The mouse in the main window's coordinates (points, y down), even over a page (a native
/// view Velvet gets no events from). None before the window is known.
pub fn mouse_in_main() -> Option<(f32, f32)> {
    let mwin = MAIN_WIN.with(|m| m.get());
    if mwin.is_null() {
        return None;
    }
    let (mx, my) = mouse_on_screen();
    unsafe {
        let f: Rect = msg_send![mwin, frame];
        Some(((mx - f.x) as f32, (f.y + f.h - my) as f32))
    }
}

/// Whether the left mouse button is down right now.
pub fn mouse_down() -> bool {
    unsafe {
        let b: u64 = msg_send![class!(NSEvent), pressedMouseButtons];
        b & 1 == 1
    }
}
