//! Dock icon badge: shows how many timers are running, like an unread counter.

/// Sets the Dock badge to `count`, or clears it when `count` is 0.
/// Cheap to call every frame: AppKit is only touched when the number changes.
#[cfg(target_os = "macos")]
pub fn set_running_badge(count: usize) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SHOWN: AtomicUsize = AtomicUsize::new(0);
    if SHOWN.load(Ordering::Relaxed) == count {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    tile.setBadgeLabel(label.as_deref());
    SHOWN.store(count, Ordering::Relaxed);
}

#[cfg(not(target_os = "macos"))]
pub fn set_running_badge(_count: usize) {}
