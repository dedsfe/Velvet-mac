//! Floating chrome (title pills, agent dock, menus) as tiny borderless child windows.
//! Each one has native Liquid Glass behind its content, and because it sits *above*
//! the main window, the glass bends and blurs the terminal underneath it.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    div, point, px, size, AnyWindowHandle, App, AppContext, Bounds, Context, IntoElement, ParentElement, Pixels, Render,
    Styled, Subscription, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};

use crate::workspace::{overlay_content, Action, Dispatch, Velvet};

pub const SLOTS: usize = 8;
/// A page's buttons (move, browser mode, the Mac's lights), floating over its corner.
pub const PILL_SLOT: usize = 7;
/// The dock at the bottom right (agent rings, mic).
const DOCK_SLOT: usize = 3;
pub const RADII: [f32; SLOTS] = [20.0, 20.0, 20.0, 21.0, 18.0, 17.5, 16.0, 17.0];

thread_local! {
    /// Frame (main-window coords) and opacity for each slot, written by the main view.
    pub static FRAMES: RefCell<[Option<(Bounds<Pixels>, f32)>; SLOTS]> = const { RefCell::new([None; SLOTS]) };
    /// Whether each slot drew itself visible last time. A hidden slot (alpha 0, parked 10×10)
    /// skips redrawing on every change of the main view: 8 glass windows repainting on every
    /// keystroke and agent tick was most of Velvet's idle CPU and WindowServer's.
    static SHOWN: [std::cell::Cell<bool>; SLOTS] = const { [const { std::cell::Cell::new(true) }; SLOTS] };
    static VIEWS: RefCell<Vec<(usize, WeakEntity<Overlay>)>> = const { RefCell::new(Vec::new()) };
}

fn visible(slot: usize) -> bool {
    FRAMES.with(|f| f.borrow()[slot].is_some())
}

/// Called by the main view after it writes FRAMES: slots that just appeared draw now.
pub fn wake_new(prev: &[Option<(Bounds<Pixels>, f32)>; SLOTS], cx: &mut gpui::App) {
    let now = FRAMES.with(|f| *f.borrow());
    let woke: Vec<WeakEntity<Overlay>> = VIEWS.with(|v| {
        v.borrow().iter().filter(|(s, _)| prev[*s].is_none() && now[*s].is_some() && !SHOWN.with(|sh| sh[*s].get())).map(|(_, w)| w.clone()).collect()
    });
    if woke.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        for w in woke {
            if let Some(o) = w.upgrade() {
                o.update(cx, |_, cx| cx.notify());
            }
        }
    });
}

pub struct Overlay {
    slot: usize,
    velvet: WeakEntity<Velvet>,
    dispatch: Dispatch,
    adopted: bool,
    ticking: bool,
    _obs: Option<Subscription>,
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.adopted {
            crate::glass::adopt_child(window, self.slot, RADII[self.slot]);
            self.adopted = true;
        }
        let shown = visible(self.slot);
        SHOWN.with(|s| s[self.slot].set(shown));
        if !shown {
            return div().into_any_element();
        }
        let Some(v) = self.velvet.upgrade() else { return div().into_any_element() };
        let v = v.read(cx);
        if v.anim {
            window.request_animation_frame();
        } else if v.anim_slow && self.slot == DOCK_SLOT && !self.ticking {
            // The comet round a working agent's ring: ~20 fps, and only in the dock's window.
            self.ticking = true;
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                let _ = this.update(cx, |o, _| o.ticking = false);
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
        }
        let el = overlay_content(v, self.slot, self.dispatch.clone(), cx);
        if v.chat_stick.get() > 0 {
            window.request_animation_frame();
        }
        // The thin light rim that makes each piece read as glass on the black canvas (as in Govi).
        div()
            .size_full()
            .rounded(gpui::px(RADII[self.slot]))
            .border_1()
            .border_color(gpui::hsla(0., 0., 1., 0.14))
            // Over anything light (a white page behind the window, the white background) the
            // glass turns pale and the white icons vanish: a dark floor keeps them readable.
            // Menus share the toolbar's material: the same rim, a lighter floor so the glass shows.
            .bg(gpui::hsla(0., 0., 0.08, if crate::theme::mode() == 2 { 0.80 } else if self.slot == PILL_SLOT { 0.22 } else if self.slot == 4 || self.slot == 3 { 0.42 } else { 0.55 }))
            .child(el)
            .into_any_element()
    }
}

pub fn spawn_all(velvet: WeakEntity<Velvet>, main: AnyWindowHandle, cx: &mut App) {
    for slot in 0..SLOTS {
        let vel = velvet.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(40.), px(30.))))),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let _ = cx.open_window(options, move |_, cx| {
            cx.new(|cx| {
                // Hidden slots stay asleep; wake_new() brings them back when they appear.
                let obs = vel.upgrade().map(|v| cx.observe(&v, move |_, _, cx| {
                    if visible(slot) || SHOWN.with(|s| s[slot].get()) {
                        cx.notify();
                    }
                }));
                VIEWS.with(|v| v.borrow_mut().push((slot, cx.entity().downgrade())));
                let target = vel.clone();
                // Clicks run on the main window, after this event finishes.
                let dispatch: Dispatch = Rc::new(move |a: Action, cx: &mut App| {
                    let target = target.clone();
                    cx.defer(move |cx| {
                        let _ = main.update(cx, |_, window, cx| {
                            // Hovering a row only moves the highlight: it must not pull Velvet to the front.
                            if !matches!(a, Action::PalSel(_)) {
                                window.activate_window();
                            }
                            if let Some(v) = target.upgrade() {
                                v.update(cx, |v, cx| v.run(a, window, cx));
                            }
                        });
                    });
                });
                Overlay { slot, velvet: vel, dispatch, adopted: false, ticking: false, _obs: obs }
            })
        });
    }
}
