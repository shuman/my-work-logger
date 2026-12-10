//! Seamless title bar support: the app draws under a transparent macOS title bar,
//! and the red/yellow/green window buttons are re-centred inside our taller header.

/// Height of the app header the window buttons are centred in (logical points).
pub const HEADER_HEIGHT: f32 = 56.0;
/// Space kept free at the left of the header for the window buttons.
pub const TRAFFIC_LIGHTS_WIDTH: f32 = 78.0;

/// Positions the window buttons so they sit vertically centred in the header,
/// `left` points from the window edge. AppKit lays the title bar out again on
/// resize and focus changes, so this is cheap to call every frame.
#[cfg(target_os = "macos")]
pub fn align_traffic_lights(frame: &eframe::Frame, left: f64, header_h: f64) {
    use objc2_app_kit::{NSView, NSWindowButton, NSWindowStyleMask};
    use objc2_foundation::NSPoint;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = frame.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: winit hands out a valid NSView for the lifetime of the window, and
    // eframe calls `update` on the main thread, where AppKit objects may be used.
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else {
        return;
    };
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return; // In full screen the system shows its own slide-down title bar
    }
    let buttons = [
        window.standardWindowButton(NSWindowButton::CloseButton),
        window.standardWindowButton(NSWindowButton::MiniaturizeButton),
        window.standardWindowButton(NSWindowButton::ZoomButton),
    ];
    let [Some(close), Some(mini), Some(zoom)] = buttons else {
        return;
    };
    // close -> NSTitlebarView -> NSTitlebarContainerView
    let Some(titlebar) = (unsafe { close.superview() }) else {
        return;
    };
    let Some(container) = (unsafe { titlebar.superview() }) else {
        return;
    };

    // AppKit re-lays the title bar out on every step of a resize/zoom animation;
    // hook it so the buttons are corrected in the same pass instead of a frame later
    hooks::configure(left, header_h);
    unsafe {
        hooks::install(&container, hooks::Kind::Container);
        hooks::install(&titlebar, hooks::Kind::TitlebarView);
        for button in [&close, &mini, &zoom] {
            hooks::install(button, hooks::Kind::Button);
        }
    }

    // Make the title bar strip as tall as our header, pinned to the window top
    let win_h = window.frame().size.height;
    let mut bar = container.frame();
    if (bar.size.height - header_h).abs() > 0.5 || (bar.origin.y - (win_h - header_h)).abs() > 0.5 {
        bar.size.height = header_h;
        bar.origin.y = win_h - header_h;
        container.setFrame(bar);
    }

    let spacing = 20.0;
    for (i, button) in [close, mini, zoom].iter().enumerate() {
        let f = button.frame();
        let origin = NSPoint::new(
            left + i as f64 * spacing,
            ((header_h - f.size.height) * 0.5).round(),
        );
        if (f.origin.x - origin.x).abs() > 0.5 || (f.origin.y - origin.y).abs() > 0.5 {
            button.setFrameOrigin(origin);
        }
    }
}

/// Runtime subclasses of AppKit's title bar views that clamp their geometry, so
/// the window buttons never flash back to the stock position mid-animation.
#[cfg(target_os = "macos")]
mod hooks {
    use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
    use objc2::{msg_send, sel};
    use objc2_app_kit::{NSView, NSWindowButton, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use std::ffi::CString;
    use std::sync::atomic::{AtomicU64, Ordering};

    const PREFIX: &str = "MWLHooked_";
    static LEFT: AtomicU64 = AtomicU64::new(0);
    static HEADER_H: AtomicU64 = AtomicU64::new(0);

    #[derive(Clone, Copy)]
    pub enum Kind {
        Container,
        TitlebarView,
        Button,
    }

    pub fn configure(left: f64, header_h: f64) {
        LEFT.store(left.to_bits(), Ordering::Relaxed);
        HEADER_H.store(header_h.to_bits(), Ordering::Relaxed);
    }

    fn header_h() -> f64 {
        f64::from_bits(HEADER_H.load(Ordering::Relaxed))
    }

    /// Swaps `view`'s class for our hooking subclass (once per view).
    pub unsafe fn install(view: &NSView, kind: Kind) {
        let obj: &AnyObject = view.as_ref();
        if hooked_base(obj).is_some() {
            return;
        }
        let original = obj.class();
        let name = CString::new(format!("{PREFIX}{}", original.name().to_string_lossy())).unwrap();
        let class = match AnyClass::get(&name) {
            Some(class) => class,
            None => {
                let Some(mut builder) = ClassBuilder::new(&name, original) else {
                    return;
                };
                match kind {
                    Kind::Container => {
                        builder.add_method(
                            sel!(setFrame:),
                            container_set_frame as unsafe extern "C-unwind" fn(_, _, _),
                        );
                        builder.add_method(
                            sel!(setFrameSize:),
                            container_set_frame_size as unsafe extern "C-unwind" fn(_, _, _),
                        );
                        builder.add_method(
                            sel!(setFrameOrigin:),
                            container_set_frame_origin as unsafe extern "C-unwind" fn(_, _, _),
                        );
                    }
                    Kind::TitlebarView => {
                        builder.add_method(
                            sel!(layout),
                            titlebar_layout as unsafe extern "C-unwind" fn(_, _),
                        );
                        builder.add_method(
                            sel!(resizeSubviewsWithOldSize:),
                            titlebar_resize_subviews as unsafe extern "C-unwind" fn(_, _, _),
                        );
                    }
                    Kind::Button => {
                        builder.add_method(
                            sel!(setFrame:),
                            button_set_frame as unsafe extern "C-unwind" fn(_, _, _),
                        );
                        builder.add_method(
                            sel!(setFrameOrigin:),
                            button_set_frame_origin as unsafe extern "C-unwind" fn(_, _, _),
                        );
                    }
                }
                builder.register()
            }
        };
        AnyObject::set_class(obj, class);
    }

    /// The original AppKit class beneath our subclass (robust to KVO's own subclassing).
    fn hooked_base(obj: &AnyObject) -> Option<&'static AnyClass> {
        let mut class = Some(obj.class());
        while let Some(c) = class {
            if c.name().to_bytes().starts_with(PREFIX.as_bytes()) {
                return c.superclass();
            }
            class = c.superclass();
        }
        None
    }

    unsafe fn as_view(obj: &AnyObject) -> &NSView {
        &*(obj as *const AnyObject as *const NSView)
    }

    /// Window height, or None when we should leave AppKit alone (full screen).
    unsafe fn managed_window_height(obj: &AnyObject) -> Option<f64> {
        let window = as_view(obj).window()?;
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) || header_h() <= 0.0 {
            return None;
        }
        Some(window.frame().size.height)
    }

    unsafe extern "C-unwind" fn container_set_frame(this: &AnyObject, _: Sel, mut rect: NSRect) {
        let Some(base) = hooked_base(this) else { return };
        if let Some(win_h) = managed_window_height(this) {
            rect.size.height = header_h();
            rect.origin.y = win_h - header_h();
        }
        let _: () = msg_send![super(this, base), setFrame: rect];
    }

    unsafe extern "C-unwind" fn container_set_frame_size(this: &AnyObject, _: Sel, mut size: NSSize) {
        let Some(base) = hooked_base(this) else { return };
        if managed_window_height(this).is_some() {
            size.height = header_h();
        }
        let _: () = msg_send![super(this, base), setFrameSize: size];
    }

    unsafe extern "C-unwind" fn container_set_frame_origin(this: &AnyObject, _: Sel, mut origin: NSPoint) {
        let Some(base) = hooked_base(this) else { return };
        if let Some(win_h) = managed_window_height(this) {
            origin.y = win_h - header_h();
        }
        let _: () = msg_send![super(this, base), setFrameOrigin: origin];
    }

    /// AppKit's own layout pass (Auto Layout) moves the buttons back to their stock
    /// spot without going through `setFrame:`, so re-place them right after it.
    unsafe fn replace_buttons(titlebar: &AnyObject) {
        let Some(window) = as_view(titlebar).window() else { return };
        for b in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = window.standardWindowButton(b) {
                let obj: &AnyObject = button.as_ref();
                let f = button.frame();
                if let Some(o) = button_origin(obj, f.size.height) {
                    if (f.origin.x - o.x).abs() > 0.1 || (f.origin.y - o.y).abs() > 0.1 {
                        button.setFrameOrigin(o);
                    }
                }
            }
        }
    }

    unsafe extern "C-unwind" fn titlebar_layout(this: &AnyObject, _: Sel) {
        let Some(base) = hooked_base(this) else { return };
        let _: () = msg_send![super(this, base), layout];
        replace_buttons(this);
    }

    unsafe extern "C-unwind" fn titlebar_resize_subviews(this: &AnyObject, _: Sel, old: NSSize) {
        let Some(base) = hooked_base(this) else { return };
        let _: () = msg_send![super(this, base), resizeSubviewsWithOldSize: old];
        replace_buttons(this);
    }

    /// Where a window button belongs, given its height.
    unsafe fn button_origin(this: &AnyObject, height: f64) -> Option<NSPoint> {
        managed_window_height(this)?;
        let window = as_view(this).window()?;
        let index = [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ]
        .iter()
        .position(|&b| {
            window
                .standardWindowButton(b)
                .is_some_and(|btn| std::ptr::eq(&*btn as *const _ as *const AnyObject, this))
        })?;
        let left = f64::from_bits(LEFT.load(Ordering::Relaxed));
        Some(NSPoint::new(
            left + index as f64 * 20.0,
            ((header_h() - height) * 0.5).round(),
        ))
    }

    unsafe extern "C-unwind" fn button_set_frame(this: &AnyObject, _: Sel, mut rect: NSRect) {
        let Some(base) = hooked_base(this) else { return };
        if let Some(origin) = button_origin(this, rect.size.height) {
            rect.origin = origin;
        }
        let _: () = msg_send![super(this, base), setFrame: rect];
    }

    unsafe extern "C-unwind" fn button_set_frame_origin(this: &AnyObject, _: Sel, mut origin: NSPoint) {
        let Some(base) = hooked_base(this) else { return };
        let height = as_view(this).frame().size.height;
        if let Some(o) = button_origin(this, height) {
            origin = o;
        }
        let _: () = msg_send![super(this, base), setFrameOrigin: origin];
    }
}

/// Keeps window resizes (including the maximize/restore animation) looking like the
/// window frame simply growing or shrinking: the last rendered frame stays pinned
/// to the top-left at its real size instead of being stretched to the new bounds,
/// and any newly exposed area shows the app background colour until the next frame.
#[cfg(target_os = "macos")]
pub fn pin_content_during_resize(frame: &eframe::Frame, bg: eframe::egui::Color32) {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_app_kit::{NSColor, NSView};
    use objc2_foundation::NSString;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::Mutex;

    // (window pointer, background) we last configured; skip work when unchanged
    static DONE: Mutex<Option<(usize, [u8; 4])>> = Mutex::new(None);

    let Ok(handle) = frame.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let key = (appkit.ns_view.as_ptr() as usize, bg.to_array());
    if let Ok(done) = DONE.lock() {
        if *done == Some(key) {
            return;
        }
    }
    // SAFETY: valid NSView from winit; `update` runs on the main thread.
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else {
        return;
    };
    let Some(metal_class) = AnyClass::get(c"CAMetalLayer") else {
        return;
    };

    unsafe {
        let root: *mut AnyObject = msg_send![view, layer];
        if root.is_null() {
            return;
        }
        let sublayers: *mut AnyObject = msg_send![root, sublayers];
        if sublayers.is_null() {
            return; // wgpu hasn't attached its layer yet; try again next frame
        }
        let count: usize = msg_send![sublayers, count];
        let mut pinned = false;
        for i in 0..count {
            let layer: *mut AnyObject = msg_send![sublayers, objectAtIndex: i];
            let is_metal: bool = msg_send![layer, isKindOfClass: metal_class];
            if !is_metal {
                continue;
            }
            // The Metal layer reports flipped contents, so in on-screen terms
            // "bottomLeft" is what keeps the old frame glued to the window's top edge
            let gravity = NSString::from_str("bottomLeft");
            let _: () = msg_send![layer, setContentsGravity: &*gravity];
            pinned = true;
        }
        if !pinned {
            return;
        }
    }

    let [r, g, b, _] = bg.to_array();
    let color = NSColor::colorWithSRGBRed_green_blue_alpha(
        r as f64 / 255.0,
        g as f64 / 255.0,
        b as f64 / 255.0,
        1.0,
    );
    window.setBackgroundColor(Some(&color));
    if let Ok(mut done) = DONE.lock() {
        *done = Some(key);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn pin_content_during_resize(_frame: &eframe::Frame, _bg: eframe::egui::Color32) {}

#[cfg(not(target_os = "macos"))]
pub fn align_traffic_lights(_frame: &eframe::Frame, _left: f64, _header_h: f64) {}


