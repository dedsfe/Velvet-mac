//! The chat bubbles in the macOS menu bar: a tap opens a small glass window with the
//! channels (latest messages, write, attach), without bringing Velvet to the front.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Mutex, OnceLock},
};

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use gpui::{
    div, point, px, size, AnyWindowHandle, App, AppContext, Bounds, Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Render, Styled, Subscription, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use objc::{
    class,
    declare::ClassDecl,
    msg_send,
    runtime::{Object, Sel},
    sel, sel_impl,
};

use crate::workspace::{Action, Dispatch, Velvet};

pub const W: f32 = 380.0;
pub const H: f32 = 560.0;

static TX: OnceLock<Mutex<UnboundedSender<()>>> = OnceLock::new();
/// The popup is made once and then only shown and hidden: closing a window of this
/// kind trips gpui when it's freed.
/// While a file picker is up the popup loses focus on purpose: don't hide it then.
static HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn hold(on: bool) {
    HOLD.store(on, std::sync::atomic::Ordering::SeqCst);
}

pub fn hide() {
    let win = WIN.with(|w| w.get());
    if !win.is_null() {
        unsafe {
            let _: () = msg_send![win, orderOut: std::ptr::null_mut::<Object>()];
        }
    }
}

/// Brings the made-once popup back under the bubbles, taking the keyboard.
pub fn show() {
    let win = WIN.with(|w| w.get());
    if win.is_null() {
        return;
    }
    let b = popup_bounds();
    unsafe {
        let screens: *mut Object = msg_send![class!(NSScreen), screens];
        let main: *mut Object = msg_send![screens, objectAtIndex: 0usize];
        let sf: Rect = msg_send![main, frame];
        let (x, top) = (f32::from(b.origin.x) as f64, f32::from(b.origin.y) as f64);
        let r = Rect { x, y: sf.h - top - H as f64, w: W as f64, h: H as f64 };
        let _: () = msg_send![win, setFrame: r display: true];
        let _: () = msg_send![win, makeKeyAndOrderFront: std::ptr::null_mut::<Object>()];
    }
}

thread_local! {
    static BUTTON: Cell<*mut Object> = const { Cell::new(std::ptr::null_mut()) };
    static BADGE: RefCell<String> = const { RefCell::new(String::new()) };
    static WIN: Cell<*mut Object> = const { Cell::new(std::ptr::null_mut()) };
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

extern "C" fn clicked(_: &Object, _: Sel, _: *mut Object) {
    if let Some(tx) = TX.get().and_then(|t| t.lock().ok()) {
        let _ = tx.unbounded_send(());
    }
}

#[link(name = "objc")]
unsafe extern "C" {
    fn object_setClass(obj: *mut Object, cls: *const objc::runtime::Class) -> *const objc::runtime::Class;
}

extern "C" fn yes(_: &Object, _: Sel) -> objc::runtime::BOOL {
    objc::runtime::YES
}

fn ns_string(s: &str) -> *mut Object {
    let c = std::ffi::CString::new(s).unwrap_or_default();
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

/// Puts the bubbles in the menu bar; every tap comes out of the receiver.
pub fn install() -> Option<UnboundedReceiver<()>> {
    let (tx, rx) = unbounded();
    TX.set(Mutex::new(tx)).ok()?;
    unsafe {
        let mut decl = ClassDecl::new("VelvetBarTarget", class!(NSObject))?;
        decl.add_method(sel!(clicked:), clicked as extern "C" fn(&Object, Sel, *mut Object));
        let cls = decl.register();
        let target: *mut Object = msg_send![cls, new];
        let bar: *mut Object = msg_send![class!(NSStatusBar), systemStatusBar];
        let item: *mut Object = msg_send![bar, statusItemWithLength: -1.0f64];
        let _: *mut Object = msg_send![item, retain];
        let button: *mut Object = msg_send![item, button];
        if button.is_null() {
            return None;
        }
        let img: *mut Object = msg_send![class!(NSImage), imageWithSystemSymbolName: ns_string("bubble.left.and.bubble.right") accessibilityDescription: ns_string("Velvet channels")];
        if !img.is_null() {
            let _: () = msg_send![img, setTemplate: true];
            let _: () = msg_send![button, setImage: img];
        }
        let _: () = msg_send![button, setImagePosition: 2i64]; // image left of the count
        let _: () = msg_send![button, setTarget: target];
        let _: () = msg_send![button, setAction: sel!(clicked:)];
        BUTTON.with(|b| b.set(button));
    }
    Some(rx)
}

/// The unread count beside the bubbles (nothing when it's 0).
pub fn set_badge(n: usize) {
    let t = if n == 0 { String::new() } else { format!(" {n}") };
    if BADGE.with(|b| *b.borrow() == t) {
        return;
    }
    BADGE.with(|b| *b.borrow_mut() = t.clone());
    let button = BUTTON.with(|b| b.get());
    if !button.is_null() {
        unsafe {
            let _: () = msg_send![button, setTitle: ns_string(&t)];
        }
    }
}

/// Where the popup goes: centred under the bubbles, in screen coords with y down.
pub fn popup_bounds() -> Bounds<gpui::Pixels> {
    let button = BUTTON.with(|b| b.get());
    unsafe {
        let screens: *mut Object = msg_send![class!(NSScreen), screens];
        let main: *mut Object = msg_send![screens, objectAtIndex: 0usize];
        let sf: Rect = msg_send![main, frame];
        let (cx, top) = if button.is_null() {
            (sf.w - 200.0, 30.0)
        } else {
            let win: *mut Object = msg_send![button, window];
            let f: Rect = msg_send![win, frame];
            (f.x + f.w / 2.0, sf.h - f.y + 6.0)
        };
        let x = (cx - W as f64 / 2.0).clamp(8.0, (sf.w - W as f64 - 8.0).max(8.0));
        Bounds::new(point(px(x as f32), px(top as f32)), size(px(W), px(H)))
    }
}

/// Liquid Glass behind a standalone window, like the rest of Velvet's chrome.
fn glass(window: &Window, radius: f64, popup: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(h) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(h) = h.as_raw() else { return };
    let view = h.ns_view.as_ptr() as *mut Object;
    unsafe {
        let win: *mut Object = msg_send![view, window];
        if !popup {
            let _: () = msg_send![win, setOpaque: false];
            let clear: *mut Object = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![win, setBackgroundColor: clear];
            let dark: *mut Object = msg_send![class!(NSAppearance), appearanceNamed: ns_string("NSAppearanceNameDarkAqua")];
            let _: () = msg_send![win, setAppearance: dark];
            add_glass(view, radius);
            return;
        }
        // The glass pieces taught this panel class to refuse focus; this one instance gets a
        // subclass of its own that says yes, so typing lands here.
        let cur = objc::runtime::object_getClass(win);
        let sub = objc::runtime::Class::get("VelvetMiniPanel").or_else(|| {
            let mut d = ClassDecl::new("VelvetMiniPanel", &*cur)?;
            d.add_method(sel!(canBecomeKeyWindow), yes as extern "C" fn(&Object, Sel) -> objc::runtime::BOOL);
            d.add_method(sel!(canBecomeMainWindow), yes as extern "C" fn(&Object, Sel) -> objc::runtime::BOOL);
            Some(d.register())
        });
        if let Some(sub) = sub {
            object_setClass(win, sub);
        }
        let _: () = msg_send![win, makeKeyAndOrderFront: std::ptr::null_mut::<Object>()];
        WIN.with(|w| w.set(win));
        let _: () = msg_send![win, setOpaque: false];
        let clear: *mut Object = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![win, setBackgroundColor: clear];
        let _: () = msg_send![win, setHasShadow: true];
        let _: () = msg_send![win, setLevel: 101i64]; // over everything, like a menu
        let _: () = msg_send![win, setCollectionBehavior: (1u64 << 0) | (1u64 << 8)]; // every Space, full screen too
        let dark: *mut Object = msg_send![class!(NSAppearance), appearanceNamed: ns_string("NSAppearanceNameDarkAqua")];
        let _: () = msg_send![win, setAppearance: dark];
        add_glass(view, radius);
    }
}

unsafe fn add_glass(view: *mut Object, radius: f64) {
    unsafe {
        let superview: *mut Object = msg_send![view, superview];
        if superview.is_null() {
            return;
        }
        let bounds: Rect = msg_send![superview, bounds];
        let g: *mut Object = if let Some(cls) = objc::runtime::Class::get("NSGlassEffectView") {
            let g: *mut Object = msg_send![cls, alloc];
            let g: *mut Object = msg_send![g, initWithFrame: bounds];
            let _: () = msg_send![g, setCornerRadius: radius];
            let _: () = msg_send![g, setStyle: 0i64];
            let tint: *mut Object = msg_send![class!(NSColor), colorWithCalibratedRed: 0.035f64 green: 0.03f64 blue: 0.03f64 alpha: 0.86f64];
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
            let _: () = msg_send![layer, setCornerRadius: radius];
            let _: () = msg_send![layer, setMasksToBounds: true];
            g
        };
        let _: () = msg_send![g, setAutoresizingMask: 18u64];
        let _: () = msg_send![superview, addSubview: g positioned: -1i64 relativeTo: view];
    }
}

pub struct Mini {
    /// false: the menu-bar popup; true: the channel popped out into a window of its own.
    window_mode: bool,
    velvet: WeakEntity<Velvet>,
    dispatch: Dispatch,
    adopted: bool,
    focus: gpui::FocusHandle,
    _subs: Vec<Subscription>,
}

impl Render for Mini {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.adopted {
            glass(window, if self.window_mode { 12.0 } else { 18.0 }, !self.window_mode);
            self.adopted = true;
            window.focus(&self.focus);
        }
        let Some(v) = self.velvet.upgrade() else { return div().into_any_element() };
        let me = self.velvet.clone();
        let wm = self.window_mode;
        let el = crate::workspace::mini_content(v.read(cx), self.dispatch.clone(), cx, self.window_mode, f32::from(window.viewport_size().width));
        if v.read(cx).chat_stick.get() > 0 {
            window.request_animation_frame();
        }
        div()
            .id("mini")
            .track_focus(&self.focus)
            .size_full()
            .rounded(px(if self.window_mode { 12. } else { 18. }))
            .border_1()
            .border_color(gpui::hsla(0., 0., 1., 0.14))
            // A dark floor under the text: over a white page the glass alone turns light grey
            // and the white letters vanish.
            .bg(gpui::hsla(0., 0., 0.07, 0.55))
            .overflow_hidden()
            .text_color(crate::theme::text())
            .font_family("SF Pro Text")
            .on_key_down(move |e: &KeyDownEvent, window, cx| {
                if let Some(v) = me.upgrade() {
                    v.update(cx, |v, cx| v.mini_key(e, window, cx, wm));
                }
                cx.stop_propagation();
            })
            .child(el)
            .into_any_element()
    }
}

/// Opens the popup; the handle closes it again.
pub fn open(velvet: WeakEntity<Velvet>, main: AnyWindowHandle, cx: &mut App) -> Option<AnyWindowHandle> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(popup_bounds())),
        titlebar: None,
        focus: true,
        show: true,
        // A non-activating panel: it takes the keyboard without bringing Velvet forward.
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let vel = velvet.clone();
    let h = cx
        .open_window(options, move |window, cx| {
            cx.new(|cx| {
                let mut subs = vec![];
                if let Some(v) = vel.upgrade() {
                    subs.push(cx.observe(&v, |_, _, cx| cx.notify()));
                }
                // Tapping somewhere else closes it, like any menu-bar popup.
                let gone = vel.clone();
                subs.push(cx.observe_window_activation(window, move |_, window, cx| {
                    if !window.is_window_active() && !HOLD.load(std::sync::atomic::Ordering::SeqCst) {
                        hide();
                        let gone = gone.clone();
                        cx.defer(move |cx| {
                            if let Some(v) = gone.upgrade() {
                                v.update(cx, |v, cx| v.mini_closed(cx));
                            }
                        });
                    }
                }));
                let target = vel.clone();
                let dispatch: Dispatch = Rc::new(move |a: Action, cx: &mut App| {
                    let target = target.clone();
                    cx.defer(move |cx| {
                        let _ = main.update(cx, |_, window, cx| {
                            if let Some(v) = target.upgrade() {
                                v.update(cx, |v, cx| v.run(a, window, cx));
                            }
                        });
                    });
                });
                Mini { window_mode: false, velvet: vel, dispatch, adopted: false, focus: cx.focus_handle(), _subs: subs }
            })
        })
        .ok()?;
    let _ = h.update(cx, |_, window, _| window.activate_window());
    Some(h.into())
}

/// The channel as a real window: traffic lights, drag it anywhere, resize, close.
pub fn open_window(velvet: WeakEntity<Velvet>, main: AnyWindowHandle, at: Bounds<gpui::Pixels>, cx: &mut App) -> Option<AnyWindowHandle> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(at)),
        titlebar: Some(gpui::TitlebarOptions { title: Some("Velvet chat".into()), appears_transparent: true, traffic_light_position: Some(point(px(14.), px(16.))) }),
        focus: true,
        show: true,
        kind: WindowKind::Normal,
        is_movable: true,
        is_resizable: true,
        is_minimizable: true,
        window_min_size: Some(size(px(320.), px(360.))),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let vel = velvet.clone();
    let h = cx
        .open_window(options, move |window, cx| {
            let gone = vel.clone();
            window.on_window_should_close(cx, move |_, cx| {
                if let Some(v) = gone.upgrade() {
                    cx.defer(move |cx| v.update(cx, |v, cx| v.chat_window_closed(cx)));
                }
                true
            });
            cx.new(|cx| {
                let mut subs = vec![];
                if let Some(v) = vel.upgrade() {
                    subs.push(cx.observe(&v, |_, _, cx| cx.notify()));
                }
                let target = vel.clone();
                let dispatch: Dispatch = Rc::new(move |a: Action, cx: &mut App| {
                    let target = target.clone();
                    cx.defer(move |cx| {
                        let _ = main.update(cx, |_, window, cx| {
                            if let Some(v) = target.upgrade() {
                                v.update(cx, |v, cx| v.run(a, window, cx));
                            }
                        });
                    });
                });
                Mini { window_mode: true, velvet: vel, dispatch, adopted: false, focus: cx.focus_handle(), _subs: subs }
            })
        })
        .ok()?;
    Some(h.into())
}
