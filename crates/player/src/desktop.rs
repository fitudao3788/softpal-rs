//! What the player asks of the desktop outside of its window.
#[cfg(not(target_os = "android"))]
use super::*;
#[cfg(not(target_os = "android"))]
use softpal_core::storage::Folder;

/// Shows a page in the browser.
#[cfg(windows)]
pub(super) fn open(page: &str) {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            w: isize,
            verb: *const u16,
            file: *const u16,
            args: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }
    let z = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (v, p) = (z("open"), z(page));
    // SAFETY: both strings are NUL terminated and outlive the call; the other pointers may be null.
    unsafe {
        ShellExecuteW(0, v.as_ptr(), p.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
    }
}

#[cfg(not(windows))]
pub(super) fn open(page: &str) {
    let _ = std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    })
    .arg(page)
    .spawn();
}

/// For trying out the list of games on a computer.
#[cfg(not(target_os = "android"))]
pub(super) struct Computer;
#[cfg(not(target_os = "android"))]
impl System for Computer {
    fn choose_folder(&self) -> Option<String> {
        Some(rfd::FileDialog::new().pick_folder()?.to_str()?.into())
    }
    fn folder(&self, place: &str) -> Arc<dyn Folder> {
        Arc::new(Disk(place.into()))
    }
}

/// What has to be said while there is no window.
pub(super) fn error(m: &str) {
    message(m, true)
}

#[cfg_attr(any(debug_assertions, target_os = "android"), expect(unused_variables))]
pub(super) fn message(text: &str, bad: bool) {
    eprintln!("{text}");
    #[cfg(not(any(debug_assertions, target_os = "android")))]
    rfd::MessageDialog::new()
        .set_level(if bad {
            rfd::MessageLevel::Error
        } else {
            rfd::MessageLevel::Info
        })
        .set_title("softpal-rs")
        .set_description(text)
        .show();
}
