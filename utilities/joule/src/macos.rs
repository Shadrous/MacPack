//! The thin AppKit layer GPUI doesn't cover: the menu bar status item, a
//! click-outside monitor, and rasterising app icons / SF Symbols to PNG so
//! GPUI can draw them.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBitmapImageFileType, NSBitmapImageRep,
    NSCellImagePosition, NSCompositingOperation, NSDeviceRGBColorSpace, NSEvent, NSEventMask,
    NSFont, NSFontWeightMedium, NSGraphicsContext, NSImage, NSScreen, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength, NSWindow, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;
use std::ptr::NonNull;

/// Hide from the Dock and the app switcher: we live in the menu bar.
pub fn become_accessory_app() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    // Debug: `JOULE_APPEARANCE=light|dark` forces an appearance for screenshots.
    #[cfg(debug_assertions)]
    if let Some(mode) = std::env::var_os("JOULE_APPEARANCE") {
        use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua};
        let name = if mode == "light" { unsafe { NSAppearanceNameAqua } } else { unsafe { NSAppearanceNameDarkAqua } };
        if let Some(appearance) = NSAppearance::appearanceNamed(name) {
            app.setAppearance(Some(&appearance));
        }
    }
}

/// Rectangle of the status item, in top-left-origin global coordinates
/// (the same space GPUI uses for displays).
#[derive(Clone, Copy, Debug)]
pub struct AnchorRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

struct TargetIvars {
    on_click: Box<dyn Fn(AnchorRect)>,
    item: RefCell<Option<Retained<NSStatusItem>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "JouleStatusItemTarget"]
    #[ivars = TargetIvars]
    struct Target;

    impl Target {
        #[unsafe(method(clicked:))]
        fn clicked(&self, _sender: Option<&AnyObject>) {
            let ivars = self.ivars();
            if let Some(rect) = ivars.item.borrow().as_ref().and_then(|i| anchor_of(i, self.mtm())) {
                (ivars.on_click)(rect);
            }
        }
    }
);

fn anchor_of(item: &NSStatusItem, mtm: MainThreadMarker) -> Option<AnchorRect> {
    let window = item.button(mtm)?.window()?;
    let frame = window.frame();
    // AppKit's global space has its origin at the bottom-left of the primary
    // screen; flip it to top-left.
    let primary = NSScreen::screens(mtm).firstObject()?;
    let h = primary.frame().size.height;
    Some(AnchorRect {
        x: frame.origin.x,
        y: h - (frame.origin.y + frame.size.height),
        width: frame.size.width,
        height: frame.size.height,
    })
}

pub struct StatusItem {
    item: Retained<NSStatusItem>,
    _target: Retained<Target>,
    title: RefCell<String>,
    mtm: MainThreadMarker,
}

impl StatusItem {
    pub fn new(on_click: impl Fn(AnchorRect) + 'static) -> Self {
        let mtm = MainThreadMarker::new().expect("main thread");
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let target = Target::alloc(mtm).set_ivars(TargetIvars {
            on_click: Box::new(on_click),
            item: RefCell::new(Some(item.clone())),
        });
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };

        if let Some(button) = item.button(mtm) {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("bolt.fill"),
                Some(&NSString::from_str("Joule")),
            );
            if let Some(image) = image {
                image.setTemplate(true);
                button.setImage(Some(&image));
            }
            button.setImagePosition(NSCellImagePosition::ImageLeading);
            let font = NSFont::monospacedDigitSystemFontOfSize_weight(12.0, unsafe { NSFontWeightMedium });
            button.setFont(Some(&font));
            unsafe {
                button.setTarget(Some(&target));
                button.setAction(Some(sel!(clicked:)));
            }
        }
        Self { item, _target: target, title: RefCell::new(String::new()), mtm }
    }

    /// Text next to the bolt, e.g. "6.4 W". Empty string shows the icon alone.
    pub fn set_title(&self, title: &str) {
        if *self.title.borrow() == title {
            return;
        }
        *self.title.borrow_mut() = title.to_string();
        if let Some(button) = self.item.button(self.mtm) {
            button.setTitle(&NSString::from_str(title));
        }
    }

    pub fn anchor(&self) -> Option<AnchorRect> {
        anchor_of(&self.item, self.mtm)
    }
}

/// Calls `f` for every mouse-down in *other* apps. Drop the guard to stop.
pub struct ClickOutsideMonitor(Retained<AnyObject>);

impl ClickOutsideMonitor {
    pub fn install(f: impl Fn() + 'static) -> Option<Self> {
        let block = RcBlock::new(move |_event: NonNull<NSEvent>| f());
        let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block).map(Self)
    }
}

impl Drop for ClickOutsideMonitor {
    fn drop(&mut self) {
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

/// Rasterise an application bundle's icon to a PNG of `px`×`px` pixels.
pub fn app_icon_png(bundle_path: &str, px: usize) -> Option<Vec<u8>> {
    let image = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(bundle_path));
    rasterize(&image, px, None)
}

/// Rasterise an SF Symbol, tinted with an RGB colour, to a square PNG.
pub fn symbol_png(name: &str, px: usize, rgb: (u8, u8, u8)) -> Option<Vec<u8>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
    rasterize(&image, px, Some(rgb))
}

fn rasterize(image: &NSImage, px: usize, tint: Option<(u8, u8, u8)>) -> Option<Vec<u8>> {
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px as isize,
            px as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            (px * 4) as isize,
            32,
        )
    }?;

    // Fit the image inside the square, preserving its aspect ratio (SF
    // Symbols are rarely square).
    let size = image.size();
    let (w, h) = (size.width.max(1.0), size.height.max(1.0));
    let scale = (px as f64 / w).min(px as f64 / h);
    let (dw, dh) = (w * scale, h * scale);
    let rect = NSRect::new(NSPoint::new((px as f64 - dw) / 2.0, (px as f64 - dh) / 2.0), NSSize::new(dw, dh));

    let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&ctx));
    image.drawInRect_fromRect_operation_fraction(rect, NSRect::ZERO, NSCompositingOperation::SourceOver, 1.0);
    ctx.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();

    if let Some((r, g, b)) = tint {
        let data = rep.bitmapData();
        if data.is_null() {
            return None;
        }
        // Premultiplied RGBA: recolour every pixel, keep its coverage.
        let pixels = unsafe { std::slice::from_raw_parts_mut(data, px * px * 4) };
        for p in pixels.as_chunks_mut::<4>().0 {
            let a = p[3] as u16;
            p[0] = (r as u16 * a / 255) as u8;
            p[1] = (g as u16 * a / 255) as u8;
            p[2] = (b as u16 * a / 255) as u8;
        }
    }

    let props = NSDictionary::new();
    let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }?;
    Some(data.to_vec())
}

/// Resize the panel's native window to `height` points while keeping its top
/// edge pinned under the menu bar (AppKit would otherwise grow it upwards).
///
/// Runs on the next main-queue turn: resizing synchronously from inside a
/// GPUI frame would re-enter GPUI's resize callback while the app is borrowed.
pub fn fit_window_height(window: &gpui::Window, height: f64) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    let view = h.ns_view.as_ptr() as *mut AnyObject;
    let ns_window: Option<Retained<NSWindow>> = unsafe { msg_send![view, window] };
    let Some(ns_window) = ns_window else { return };
    let ns_window = SendPtr(ns_window);

    dispatch_main_async(move || {
        let sp = ns_window; // capture the whole Send wrapper
        let w = &sp.0;
        let frame = w.frame();
        let content = w.contentRectForFrameRect(frame);
        let chrome = frame.size.height - content.size.height;
        let new_h = height + chrome;
        if (frame.size.height - new_h).abs() < 0.5 {
            return;
        }
        let top = frame.origin.y + frame.size.height;
        let rect = NSRect::new(NSPoint::new(frame.origin.x, top - new_h), NSSize::new(frame.size.width, new_h));
        w.setFrame_display(rect, true);
    });
}

/// Tallest the window can be with its top edge where it is now: down to the
/// bottom of its screen's visible area (above the Dock), less a margin.
pub fn available_height(window: &gpui::Window) -> Option<f64> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // Debug: `JOULE_MAX_HEIGHT` pretends the screen is short.
    #[cfg(debug_assertions)]
    if let Some(h) = std::env::var("JOULE_MAX_HEIGHT").ok().and_then(|v| v.parse().ok()) {
        return Some(h);
    }
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return None };
    let view = h.ns_view.as_ptr() as *mut AnyObject;
    let ns_window: Option<Retained<NSWindow>> = unsafe { msg_send![view, window] };
    let ns_window = ns_window?;
    let screen = ns_window.screen().or_else(|| NSScreen::mainScreen(MainThreadMarker::new()?))?;
    let frame = ns_window.frame();
    let chrome = frame.size.height - ns_window.contentRectForFrameRect(frame).size.height;
    let top = frame.origin.y + frame.size.height;
    Some((top - screen.visibleFrame().origin.y - 10.0 - chrome).max(120.0))
}

struct SendPtr(Retained<NSWindow>);
// SAFETY: only dereferenced inside a block that runs on the main queue.
unsafe impl Send for SendPtr {}

unsafe extern "C" {
    static _dispatch_main_q: std::ffi::c_void;
    fn dispatch_async_f(
        queue: *const std::ffi::c_void,
        context: *mut std::ffi::c_void,
        work: extern "C" fn(*mut std::ffi::c_void),
    );
}

fn dispatch_main_async<F: FnOnce() + Send + 'static>(f: F) {
    extern "C" fn trampoline<F: FnOnce()>(ctx: *mut std::ffi::c_void) {
        let f = unsafe { Box::from_raw(ctx as *mut F) };
        f();
    }
    let ctx = Box::into_raw(Box::new(f)) as *mut std::ffi::c_void;
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, ctx, trampoline::<F>) };
}

/// Debug helper: write the panel's own window to a PNG (own windows can be
/// captured without Screen Recording permission). Used to make README shots.
#[cfg(debug_assertions)]
pub fn snapshot_window(window: &gpui::Window, path: &str) -> bool {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use core_foundation::url::CFURL;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    #[repr(C)]
    struct CGRect([f64; 4]);
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static CGRectNull: CGRect;
        fn CGWindowListCreateImage(rect: CGRect, opt: u32, window: u32, img: u32) -> *const c_void;
        fn CGImageRelease(img: *const c_void);
    }
    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageDestinationCreateWithURL(url: *const c_void, ty: *const c_void, n: usize, o: *const c_void) -> *const c_void;
        fn CGImageDestinationAddImage(d: *const c_void, img: *const c_void, o: *const c_void);
        fn CGImageDestinationFinalize(d: *const c_void) -> bool;
    }

    let Ok(handle) = HasWindowHandle::window_handle(window) else { return false };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return false };
    let view = h.ns_view.as_ptr() as *mut AnyObject;
    let ns_window: Option<Retained<NSWindow>> = unsafe { msg_send![view, window] };
    let Some(ns_window) = ns_window else { return false };
    let number = ns_window.windowNumber() as u32;
    unsafe {
        // IncludingWindow, BoundsIgnoreFraming | BestResolution
        let img = CGWindowListCreateImage(CGRect(CGRectNull.0), 1 << 3, number, 1 | (1 << 3));
        if img.is_null() {
            return false;
        }
        let url = CFURL::from_path(path, false).expect("path");
        let ty = CFString::new("public.png");
        let dest = CGImageDestinationCreateWithURL(
            url.as_concrete_TypeRef() as _,
            ty.as_concrete_TypeRef() as _,
            1,
            std::ptr::null(),
        );
        let ok = !dest.is_null() && {
            CGImageDestinationAddImage(dest, img, std::ptr::null());
            CGImageDestinationFinalize(dest)
        };
        if !dest.is_null() {
            core_foundation_sys::base::CFRelease(dest);
        }
        CGImageRelease(img);
        ok
    }
}
