//! Links that an app on the Mac opens, for the browser on this computer.
use crate::protocol::web_link;
use sdl3_sys::everything::SDL_OpenURL;
use std::ffi::CString;
use url::Url;

// Spelled the standard way, so that nothing in it means more to a shell script
// or browser than a page.
fn address(link: &str) -> Option<CString> {
    let url = web_link(link).then(|| Url::parse(link).ok()).flatten()?;
    CString::new(String::from(url)).ok()
}

pub fn open(link: &str) -> bool {
    address(link).is_some_and(|url| unsafe { SDL_OpenURL(url.as_ptr()) })
}

#[test]
fn only_pages_open() {
    let same = |link: &str| address(link).unwrap().into_string().unwrap();
    assert_eq!(
        same("https://a.example/?b=1&c=%27#d"),
        "https://a.example/?b=1&c=%27#d"
    );
    assert_eq!(same("HTTPS://A.example/`x`"), "https://a.example/%60x%60");
    for link in [
        "https://",
        "http://a b/",
        "ftp://a.example/",
        "https://a.example:x/",
    ] {
        assert!(address(link).is_none(), "{link}");
    }
}
