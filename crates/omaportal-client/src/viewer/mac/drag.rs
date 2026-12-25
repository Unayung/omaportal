//! Files that are dragged out of an app of the other computer.
use super::cocoa;
use crate::viewer::{display::Display, downloads::Delivery, overlay};
use anyhow::Result;
use std::{ffi::c_void, ptr::null_mut, sync::Arc};

unsafe extern "C" {
    fn omaportal_drag(
        window: *mut c_void,
        pixels: *const u8,
        width: i32,
        height: i32,
        stride: i32,
        context: *mut c_void,
    ) -> bool;
}

/// SAFETY: The other side has a reference until it says otherwise.
unsafe fn delivery<'a>(context: *mut c_void) -> &'a Delivery {
    unsafe { &*context.cast_const().cast() }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportal_dragged(context: *mut c_void, length: *mut usize) -> *mut u8 {
    let files = unsafe { delivery(context) }.uris();
    if files.is_empty() {
        return null_mut();
    }
    // SAFETY: It has room for all of them, or is null.
    unsafe {
        let copy: *mut u8 = libc::malloc(files.len()).cast();
        if !copy.is_null() {
            copy.copy_from_nonoverlapping(files.as_ptr(), files.len());
            *length = files.len();
        }
        copy
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportal_drag_ready(context: *mut c_void) -> bool {
    unsafe { delivery(context) }.settled()
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportal_dropped(context: *mut c_void, back: bool) {
    unsafe { delivery(context) }.over(!back);
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportal_drag_gone(context: *mut c_void) {
    drop(unsafe { Arc::from_raw(context.cast_const().cast::<Delivery>()) });
}

impl Display {
    /// macOS lets every window do that.
    pub fn allow_drags(&self) {}
    /// Lets the drag that just left the window go on as one of this desktop.
    pub fn drag_out(&self, label: &str, delivery: &Arc<Delivery>) -> bool {
        let start = |window| -> Result<bool> {
            let mut image = overlay::dragged(label, true)?;
            let (w, h, stride) = (image.width(), image.height(), image.stride());
            let context = Arc::into_raw(delivery.clone()).cast_mut().cast();
            let pixels = image.data()?.as_ptr();
            let begun = unsafe { omaportal_drag(window, pixels, w, h, stride, context) };
            if !begun {
                unsafe { omaportal_drag_gone(context) };
            }
            Ok(begun)
        };
        let begun = cocoa(self.window).map(start);
        begun.is_some_and(|begun| {
            begun.unwrap_or_else(|e| {
                eprintln!("Could not draw what is dragged: {e}");
                false
            })
        })
    }
    /// Whether such a drag needs attention soon. macOS calls instead.
    pub fn follow_drags(&self) -> bool {
        false
    }
}

#[test]
fn whoever_gets_a_drop_waits_for_its_files() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("a b.pdf");
    std::fs::write(&file, "x")?;
    let ours = Arc::<Delivery>::default();
    let context = Arc::into_raw(ours.clone()) as usize;
    assert!(!unsafe { omaportal_drag_ready(context as *mut c_void) });
    let asked = std::thread::spawn(move || {
        let mut len = 0;
        unsafe {
            let lines = omaportal_dragged(context as *mut c_void, &mut len);
            assert!(omaportal_drag_ready(context as *mut c_void));
            let copy = std::slice::from_raw_parts(lines, len).to_vec();
            libc::free(lines.cast());
            omaportal_dropped(context as *mut c_void, true);
            omaportal_drag_gone(context as *mut c_void);
            copy
        }
    });
    ours.arrived(vec![file.clone()]);
    let lines = String::from_utf8(asked.join().unwrap())?;
    assert!(lines.starts_with("file:///") && lines.ends_with("/a%20b.pdf\r\n"));
    // It came back, so nobody wanted it.
    assert!(!file.exists() && Arc::strong_count(&ours) == 1);
    Ok(())
}
