//! Windows says whether it is dark, and which color people picked for it.
use super::{Look, Values, values};
use crate::pins::Com;
use std::sync::Mutex;
use windows::{
    Foundation::TypedEventHandler,
    UI::ViewManagement::{UIColorType, UISettings},
};

const LIGHT: &str = "background = '#f3f3f3'\nforeground = '#1b1b1b'\nmuted = '#5f5f5f'\n\
                     red = '#c42b1c'\nyellow = '#9d5d00'\n";
const DARK: &str = "background = '#202020'\nforeground = '#ffffff'\nmuted = '#a0a0a0'\n\
                    red = '#ff99a4'\nyellow = '#fce100'\n";
/// Thin lines, and gray for what is selected. Text has 14 pixels, unless people want
/// more.
const SHELL: &str = "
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
const TEXT: f64 = 14.;
/// Windows 10 only has the older one, which comes in its place there.
const FONT: &str = "Segoe UI Variable Text";

fn look(dark: bool, accent: [u8; 3], larger: f64) -> Look {
    let [red, green, blue] = accent;
    let colors = if dark { DARK } else { LIGHT };
    let colors = format!("{colors}accent = '#{red:02x}{green:02x}{blue:02x}'\n");
    let mut tokens = Values::new();
    values(SHELL, &mut tokens);
    values(
        &format!("[font]\nbase-size = {}\n", TEXT * larger),
        &mut tokens,
    );
    let mut look = Look::new(Some(&colors), &tokens);
    look.accent = look.accent.readable(look.background, look.foreground);
    look.font = FONT.into();
    look
}

fn current(settings: &UISettings) -> windows::core::Result<Look> {
    let behind = settings.GetColorValue(UIColorType::Background)?;
    let dark = u32::from(behind.R) + u32::from(behind.G) + u32::from(behind.B) < 3 * 128;
    // The one that Windows itself draws its buttons with.
    let accent = settings.GetColorValue(match dark {
        true => UIColorType::AccentLight2,
        false => UIColorType::AccentDark1,
    })?;
    let accent = [accent.R, accent.G, accent.B];
    let mut look = look(dark, accent, settings.TextScaleFactor()?);
    look.motion = settings.AnimationsEnabled()?;
    Ok(look)
}

pub fn load() -> Look {
    Com::keep();
    let settings = UISettings::new();
    let known = settings.and_then(|settings| current(&settings));
    known.unwrap_or_else(|_| look(false, [0, 95, 184], 1.))
}

struct Interest {
    // None once nobody listens anymore.
    tell: Option<Box<dyn FnMut(Look) -> bool + Send>>,
    current: Look,
}

pub fn follow(mut tell: impl FnMut(Look) -> bool + Send + 'static) {
    let current = load();
    if !tell(current.clone()) {
        return;
    }
    let tell = Some(Box::new(tell) as _);
    let interest = Mutex::new(Interest { tell, current });
    let changed = std::sync::Arc::new(move || {
        let mut interest = interest.lock().unwrap();
        let look = load();
        if look != interest.current {
            interest.current = look.clone();
            if interest.tell.as_mut().is_some_and(|tell| !tell(look)) {
                interest.tell = None;
            }
        }
    });
    let listen = || -> windows::core::Result<()> {
        let settings = UISettings::new()?;
        let (colors, text) = (changed.clone(), changed.clone());
        settings.ColorValuesChanged(&TypedEventHandler::new(move |_, _| {
            colors();
            Ok(())
        }))?;
        settings.TextScaleFactorChanged(&TypedEventHandler::new(move |_, _| {
            text();
            Ok(())
        }))?;
        // It tells for as long as it exists.
        std::mem::forget(settings);
        Ok(())
    };
    let _ = listen();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_be_read_in_every_color_of_the_system() {
        let accents = [
            [0, 95, 184],
            [96, 205, 255],
            [255, 255, 0],
            [0, 0, 0],
            [255; 3],
        ];
        for dark in [false, true] {
            for accent in accents {
                let look = look(dark, accent, 1.);
                let (button, text) = look.main(false);
                assert!(look.foreground.contrast(look.background) > 12.);
                assert!(look.strong().contrast(look.background) >= 3.5, "{accent:?}");
                assert!(text.contrast(button.fill) >= 3.5, "{accent:?}");
                assert!((look.scale - 14. / 12.).abs() < 0.001);
                assert_eq!(look.popup.border.width, 1.);
            }
        }
        assert!(look(false, [0; 3], 1.5).scale > 1.7);
    }

    #[test]
    fn can_be_asked_after_a_window_took_com_away() {
        for _ in 0..2 {
            let _com = Com::start();
            assert_eq!(load().font, FONT);
        }
    }
}
