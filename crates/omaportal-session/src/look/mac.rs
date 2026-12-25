//! macOS says whether it is dark, and which color people picked for it.
use super::{Look, Values, values};
use crate::system::Words;
use std::{ffi::c_void, ptr::null};

const LIGHT: &str = "background = '#f6f6f6'\nforeground = '#1d1d1f'\nmuted = '#6e6e73'\n\
                     red = '#ff3b30'\nyellow = '#ff9500'\n";
const DARK: &str = "background = '#1e1e1e'\nforeground = '#e8e8ea'\nmuted = '#8e8e93'\n\
                    red = '#ff453a'\nyellow = '#ffd60a'\n";
/// Thin lines, and gray for what is selected. Text has 13 points.
const SHELL: &str = "
[font]
base-size = 13
[menu]
border = foreground
border-alpha = 0.16
border-width = 1
selected-background-alpha = 0.1
selected-text = foreground
[popups]
border = foreground
border-alpha = 0.16
border-width = 1
[polkit]
border = foreground
border-alpha = 0.16
border-width = 1
[controls]
normal-fill-alpha = 0.06
normal-border-alpha = 0.12
hover-cursor-fill-alpha = 0.1
hover-cursor-border-alpha = 0.2
";

type Object = *const c_void;
type Changed = extern "C" fn(Object, *mut c_void, Object, Object, Object);
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFPreferencesAnyApplication: Object;
    fn CFPreferencesAppSynchronize(app: Object) -> u8;
    fn CFPreferencesCopyAppValue(key: Object, app: Object) -> Object;
    fn CFPreferencesGetAppIntegerValue(key: Object, app: Object, exists: *mut u8) -> isize;
    fn CFPreferencesGetAppBooleanValue(key: Object, app: Object, exists: *mut u8) -> u8;
    fn CFRelease(object: Object);
    fn CFNotificationCenterGetDistributedCenter() -> Object;
    fn CFNotificationCenterAddObserver(
        center: Object,
        observer: *mut c_void,
        changed: Changed,
        name: Object,
        object: Object,
        behavior: isize,
    );
    fn CFNotificationCenterRemoveEveryObserver(center: Object, observer: *mut c_void);
}

fn look(dark: bool, accent: Option<isize>) -> Look {
    // As System Settings numbers and shows them.
    let accent = match accent {
        Some(-1) => "8c8c8c",
        Some(0) => "ff5257",
        Some(1) => "f7821b",
        Some(2) => "ffc600",
        Some(3) => "62ba46",
        Some(5) => "a550a7",
        Some(6) => "f74f9e",
        _ if dark => "0a84ff",
        _ => "007aff",
    };
    let colors = format!("{}accent = '#{accent}'\n", if dark { DARK } else { LIGHT });
    let mut tokens = Values::new();
    values(SHELL, &mut tokens);
    let mut look = Look::new(Some(&colors), &tokens);
    // A light yellow says nothing on white.
    look.accent = look.accent.readable(look.background, look.foreground);
    look.font = ".SystemUIFont".into();
    look
}

pub fn load() -> Look {
    let [style, accent, motion] =
        ["AppleInterfaceStyle", "AppleAccentColor", "reduceMotion"].map(Words::new);
    let accessibility = Words::new("com.apple.universalaccess");
    // SAFETY: All names are valid during the calls. A copy belongs to us.
    unsafe {
        let everywhere = kCFPreferencesAnyApplication;
        CFPreferencesAppSynchronize(everywhere);
        // There is only something when it is dark.
        let style = CFPreferencesCopyAppValue(style.0, everywhere);
        if !style.is_null() {
            CFRelease(style);
        }
        let mut exists = 0;
        let accent = CFPreferencesGetAppIntegerValue(accent.0, everywhere, &mut exists);
        let mut look = look(!style.is_null(), (exists != 0).then_some(accent));
        let still = CFPreferencesGetAppBooleanValue(motion.0, accessibility.0, &mut exists);
        look.motion = still == 0;
        look
    }
}

struct Interest {
    tell: Box<dyn FnMut(Look) -> bool + Send>,
    current: Look,
}
// The main thread calls this, whoever asked for it.
extern "C" fn changed(center: Object, interest: *mut c_void, _: Object, _: Object, _: Object) {
    // SAFETY: It stays until the end, and nothing else uses it.
    let listener = unsafe { &mut *interest.cast::<Interest>() };
    let look = load();
    if look != listener.current {
        listener.current = look.clone();
        if !(listener.tell)(look) {
            unsafe { CFNotificationCenterRemoveEveryObserver(center, interest) }
        }
    }
}

pub fn follow(mut tell: impl FnMut(Look) -> bool + Send + 'static) {
    let current = load();
    if !tell(current.clone()) {
        return;
    }
    let tell = Box::new(tell);
    let interest = Box::into_raw(Box::new(Interest { tell, current }));
    for name in [
        "AppleInterfaceThemeChangedNotification",
        "AppleColorPreferencesChangedNotification",
    ] {
        const AT_ONCE: isize = 4;
        let name = Words::new(name);
        // SAFETY: The interest is never freed.
        unsafe {
            let center = CFNotificationCenterGetDistributedCenter();
            let interest = interest.cast();
            CFNotificationCenterAddObserver(center, interest, changed, name.0, null(), AT_ONCE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_be_read_in_every_color_of_the_system() {
        for dark in [false, true] {
            for accent in (-1..=6).map(Some).chain([None]) {
                let look = look(dark, accent);
                let (button, text) = look.main(false);
                assert!(look.foreground.contrast(look.background) > 12.);
                assert!(look.strong().contrast(look.background) >= 3.5, "{accent:?}");
                assert!(text.contrast(button.fill) >= 3.5, "{accent:?}");
                assert!((look.scale - 13. / 12.).abs() < 0.001);
                assert_eq!(look.popup.border.width, 1.);
            }
        }
        assert_eq!(load().font, ".SystemUIFont");
    }
}
