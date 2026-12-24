//! During a call (`crate::voice`), a small bar at the top of this Mac's main screen says who
//! it's with and for how long, for the person sitting here. Viewers have their own: this
//! one is left out of what they see (`capture::leave_out`). Clicks go through it, since a
//! viewer can't tell there's anything in the way.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSColor, NSFont, NSScreen, NSTextField, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowSharingType,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

const HEIGHT: f64 = 30.0;
/// Before the dot, and after the text.
const SIDE: f64 = 14.0;
const DOT: f64 = 8.0;
/// Between the menu bar and the bar.
const BELOW: f64 = 8.0;
/// As the drawings' windows: above everything but screen savers.
const LEVEL: isize = 101;
const GREEN: [f64; 3] = [0.436, 0.863, 0.549];

struct Bar {
    window: Retained<NSWindow>,
    label: Retained<NSTextField>,
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "GlassCallBarView"]
    struct BarView;

    impl BarView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let size = self.bounds().size;
            let edge = NSRect::new(NSPoint::new(0.5, 0.5), NSSize::new(size.width - 1.0, size.height - 1.0));
            let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(edge, edge.size.height / 2.0, edge.size.height / 2.0);
            NSColor::colorWithSRGBRed_green_blue_alpha(0.03, 0.09, 0.08, 0.94).setFill();
            pill.fill();
            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.16).setStroke();
            pill.stroke();
            let [r, g, b] = GREEN;
            NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0).setFill();
            NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(SIDE, (size.height - DOT) / 2.0), NSSize::new(DOT, DOT))).fill();
        }
    }
);

/// Shows and hides the bar as calls start and end. From the menu bar's setup.
pub fn start(rt: &tokio::runtime::Handle) {
    rt.spawn(async {
        let mut calls = crate::voice::calls();
        let mut since: Option<Instant> = None;
        loop {
            let with = calls.borrow_and_update().clone();
            if with.is_empty() {
                if since.take().is_some() {
                    DispatchQueue::main().exec_async(hide);
                    let _ = tokio::task::spawn_blocking(|| super::capture::leave_out(None)).await;
                }
                if calls.changed().await.is_err() {
                    return;
                }
                continue;
            }
            let text = move |since: Instant| format!("On a call with {}  {}", with.join(", "), crate::voice::clock(since.elapsed().as_secs()));
            let at = match since {
                Some(at) => at,
                None => {
                    // Made see-through, kept out of every picture, and only then shown.
                    let at = *since.insert(Instant::now());
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    let first = text(at);
                    DispatchQueue::main().exec_async(move || {
                        let _ = tx.send(place(&first));
                    });
                    if let Ok(Some(id)) = rx.await {
                        let left_out = tokio::task::spawn_blocking(move || super::capture::leave_out(Some(id))).await;
                        if let Ok(Err(e)) = left_out {
                            tracing::warn!("the call's bar may show in viewers' pictures: {e:#}");
                        }
                    }
                    at
                }
            };
            let now = text(at);
            DispatchQueue::main().exec_async(move || {
                place(&now);
                reveal();
            });
            let next = Duration::from_millis(1000 - u64::from(at.elapsed().subsec_millis()));
            tokio::select! {
                changed = calls.changed() => if changed.is_err() { return },
                _ = tokio::time::sleep(next) => {}
            }
        }
    });
}

/// Says `text` in the bar, sized and placed for it; made (see-through) if it isn't there.
/// The window's number, for capture.
fn place(text: &str) -> Option<u32> {
    let mtm = MainThreadMarker::new()?;
    BAR.with_borrow_mut(|bar| {
        let bar = bar.get_or_insert_with(|| make(mtm));
        bar.label.setStringValue(&NSString::from_str(text));
        bar.label.sizeToFit();
        let label = bar.label.frame().size;
        let left = SIDE + DOT + 8.0;
        let size = NSSize::new((left + label.width + SIDE).ceil(), HEIGHT);
        // The screen with the menu bar.
        let area = NSScreen::screens(mtm).iter().next()?.visibleFrame();
        let at = NSPoint::new(
            (area.origin.x + (area.size.width - size.width) / 2.0).round(),
            area.origin.y + area.size.height - BELOW - size.height,
        );
        let frame = NSRect::new(at, size);
        if bar.window.frame() != frame {
            bar.window.setFrame_display(frame, true);
        }
        bar.label.setFrameOrigin(NSPoint::new(left, ((HEIGHT - label.height) / 2.0).round()));
        bar.window.orderFrontRegardless();
        u32::try_from(bar.window.windowNumber()).ok()
    })
}

fn reveal() {
    BAR.with_borrow(|bar| {
        if let Some(bar) = bar {
            bar.window.setAlphaValue(1.0);
        }
    });
}

fn hide() {
    if let Some(bar) = BAR.with_borrow_mut(Option::take) {
        bar.window.orderOut(None);
    }
}

fn make(mtm: MainThreadMarker) -> Bar {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, HEIGHT));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false)
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setIgnoresMouseEvents(true);
    window.setAlphaValue(0.0);
    window.setLevel(LEVEL);
    // Newer macOS captures these anyway: `capture::leave_out` is what keeps it out.
    window.setSharingType(NSWindowSharingType::None);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    let view: Retained<BarView> = {
        let this = BarView::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    };
    let label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    // Digits of one width, so the bar doesn't twitch as it counts.
    label.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(13.0, 0.23)));
    label.setTextColor(Some(&NSColor::whiteColor()));
    view.addSubview(&label);
    window.setContentView(Some(&view));
    Bar { window, label }
}
