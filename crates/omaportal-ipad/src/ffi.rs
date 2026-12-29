//! For Swift. include/omaportal.h says what each of these does.
use crate::{
    session::{Event, Session},
    ssh::{self, Machine},
};
use anyhow::Result;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr,
    sync::Arc,
};

type Tell = extern "C" fn(*mut c_void, u32, u64, u64, u64, *const u8, usize);
/// Swift's object, which it keeps alive until it hears of the end.
struct Listener(*mut c_void);
unsafe impl Send for Listener {}
impl Listener {
    fn hear(&self, tell: Tell, e: Event) {
        let (data, len) = (e.data.as_ptr(), e.data.len());
        tell(self.0, e.kind as u32, e.id, e.geometry, e.time, data, len);
    }
}

unsafe fn text<'a>(text: *const c_char) -> &'a str {
    unsafe { CStr::from_ptr(text) }.to_str().unwrap_or_default()
}
fn given(text: Result<String>) -> *mut c_char {
    let text = text.ok().and_then(|text| CString::new(text).ok());
    text.map_or(ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
pub extern "C" fn omaportal_new_key() -> *mut c_char {
    given(ssh::new_key())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_public_key(key: *const c_char) -> *mut c_char {
    given(ssh::public_half(unsafe { text(key) }))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_free(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn omaportal_forget() {
    ssh::forget();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_ask(
    machine: *const c_char,
    request: *const c_char,
    context: *mut c_void,
    answer: extern "C" fn(*mut c_void, bool, *const u8, usize),
) {
    let answered = serde_json::from_str::<Machine>(unsafe { text(machine) })
        .map_err(Into::into)
        .and_then(|machine| ssh::ask(&machine, unsafe { text(request) }));
    let (ok, data) = match answered {
        Ok(data) => (true, data),
        Err(e) => (false, format!("{e:#}").into_bytes()),
    };
    answer(context, ok, data.as_ptr(), data.len());
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_open(
    machine: *const c_char,
    request: *const c_char,
    context: *mut c_void,
    tell: Tell,
) -> *const Session {
    let Ok(machine) = serde_json::from_str::<Machine>(unsafe { text(machine) }) else {
        return ptr::null();
    };
    let request = unsafe { text(request) }.to_owned();
    let session = Arc::new(Session::default());
    let (own, listener) = (session.clone(), Listener(context));
    std::thread::spawn(move || {
        let listener = &listener;
        own.run(&machine, &request, |event| listener.hear(tell, event));
    });
    Arc::into_raw(session)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_ack(session: *const Session, id: u64, decode_us: u64) {
    unsafe { &*session }.ack(id, decode_us);
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_send(
    session: *const Session,
    geometry: u64,
    command: *const c_char,
) -> bool {
    unsafe { &*session }
        .input(geometry, unsafe { text(command) })
        .is_ok()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_paste(
    session: *const Session,
    geometry: u64,
    data: *const u8,
    length: usize,
) -> bool {
    let bytes = unsafe { std::slice::from_raw_parts(data, length) };
    unsafe { &*session }.paste(geometry, bytes).is_ok()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_give(
    session: *const Session,
    change: u32,
    data: *const u8,
    length: usize,
) {
    let bytes = match length {
        0 => &[],
        _ => unsafe { std::slice::from_raw_parts(data, length) },
    };
    unsafe { &*session }.give(change, bytes);
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn omaportal_close(session: *const Session) {
    let session = unsafe { Arc::from_raw(session) };
    session.close();
}
