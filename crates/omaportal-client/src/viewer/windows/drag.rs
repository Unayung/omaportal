//! Files that are dragged out of an app of the other computer.
use super::{
    canvas::Image,
    clipboard::{global, list_of},
};
use crate::viewer::{display::Display, downloads::Delivery, overlay};
use anyhow::Result;
use sdl3_sys::everything::*;
use std::{mem::ManuallyDrop, ptr::null_mut, sync::Arc};
use windows::{
    Win32::{
        Foundation::{
            DV_E_FORMATETC, E_FAIL, E_NOTIMPL, HWND, OLE_E_ADVISENOTSUPPORTED, POINT, S_OK, SIZE,
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, DATADIR_GET, DVASPECT_CONTENT, FORMATETC,
                IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA,
                STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_NONE},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            Shell::{
                CLSID_DragDropHelper, IDragSourceHelper, SHCreateDataObject, SHCreateStdEnumFmtEtc,
                SHDRAGIMAGE, SHDoDragDrop,
            },
            WindowsAndMessaging::{GetCursorPos, WindowFromPoint},
        },
    },
    core::{BOOL, HRESULT, Ref, Result as Answer, implement},
};

const LIST: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ptd: null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};
/// SAFETY: Whoever asks has one.
unsafe fn is_list(wanted: *const FORMATETC) -> bool {
    let wanted = unsafe { &*wanted };
    (wanted.cfFormat, wanted.dwAspect) == (LIST.cfFormat, LIST.dwAspect)
        && wanted.tymed & LIST.tymed != 0
}

/// What windows learn about them.
#[implement(IDataObject)]
struct Files(Arc<Delivery>);
impl IDataObject_Impl for Files_Impl {
    fn QueryGetData(&self, wanted: *const FORMATETC) -> HRESULT {
        if unsafe { is_list(wanted) } {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }
    fn GetData(&self, wanted: *const FORMATETC) -> Answer<STGMEDIUM> {
        if !unsafe { is_list(wanted) } {
            return Err(DV_E_FORMATETC.into());
        }
        // Some ask as soon as the pointer is over them. Nobody has to wait for that.
        let held = unsafe { GetAsyncKeyState(VK_LBUTTON.0.into()) } < 0;
        if held && !self.0.settled() {
            return Err(E_FAIL.into());
        }
        let files = self.0.files();
        if files.is_empty() {
            return Err(DV_E_FORMATETC.into());
        }
        Ok(STGMEDIUM {
            tymed: LIST.tymed,
            u: STGMEDIUM_0 {
                hGlobal: global(&list_of(&files))?,
            },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }
    fn EnumFormatEtc(&self, direction: u32) -> Answer<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        unsafe { SHCreateStdEnumFmtEtc(&[LIST]) }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Answer<()> {
        Err(DV_E_FORMATETC.into())
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Answer<()> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Answer<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Answer<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Answer<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

/// Hangs a picture on the pointer.
fn show(picture: Image, files: &IDataObject) -> Result<()> {
    let (cx, cy) = (picture.width(), picture.height());
    let bitmap = SHDRAGIMAGE {
        sizeDragImage: SIZE { cx, cy },
        hbmpDragImage: picture.into_bitmap()?,
        ..Default::default()
    };
    // SAFETY: The bitmap belongs to Windows after that.
    unsafe {
        let helper: IDragSourceHelper =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
        Ok(helper.InitializeFromBitmap(&bitmap, files)?)
    }
}

/// Goes on until they are dropped somewhere.
fn carry(window: HWND, label: &str, delivery: &Arc<Delivery>) -> Result<()> {
    let files: IDataObject = Files(delivery.clone()).into();
    // This one also remembers the picture.
    let files: IDataObject = unsafe { SHCreateDataObject(None, None, &files)? };
    if let Err(e) = overlay::dragged(label, true).and_then(|picture| show(picture, &files)) {
        eprintln!("Could not show what is dragged: {e:#}");
    }
    // The app that they come from doesn't get them back.
    let drops = |on| {
        for kind in [SDL_EVENT_DROP_FILE, SDL_EVENT_DROP_TEXT] {
            unsafe { SDL_SetEventEnabled(kind.0, on) };
        }
    };
    drops(false);
    let done = unsafe { SHDoDragDrop(Some(window), &files, None, DROPEFFECT_COPY) };
    drops(true);
    let mut pointer = POINT::default();
    let ours = |at| unsafe { WindowFromPoint(at) } == window;
    let back =
        done? == DROPEFFECT_NONE && unsafe { GetCursorPos(&mut pointer) }.is_ok() && ours(pointer);
    delivery.over(!back);
    Ok(())
}

impl Display {
    /// Windows lets every window do that.
    pub fn allow_drags(&self) {}
    /// Lets the drag that just left the window go on as one of this desktop. Returns at its
    /// end.
    pub fn drag_out(&self, label: &str, delivery: &Arc<Delivery>) -> bool {
        let window = unsafe {
            SDL_GetPointerProperty(
                SDL_GetWindowProperties(self.window),
                SDL_PROP_WINDOW_WIN32_HWND_POINTER,
                null_mut(),
            )
        };
        if window.is_null() {
            return false;
        }
        let carried = carry(HWND(window), label, delivery);
        carried
            .inspect_err(|e| eprintln!("Could not drag files out: {e:#}"))
            .is_ok()
    }
    /// Whether such a drag needs attention soon. There is none anymore.
    pub fn follow_drags(&self) -> bool {
        false
    }
}

#[test]
fn whoever_gets_a_drop_learns_about_its_files() -> Result<()> {
    use windows::Win32::{
        Foundation::GlobalFree,
        UI::Shell::{DragQueryFileW, HDROP},
    };
    let ours = Arc::<Delivery>::default();
    let files: IDataObject = Files(ours.clone()).into();
    let text = FORMATETC {
        cfFormat: 13,
        ..LIST
    };
    let paths = [r"C:\a b.pdf", r"C:\備忘錄.txt"];
    unsafe {
        assert!(files.QueryGetData(&LIST).is_ok() && files.QueryGetData(&text).is_err());
        assert!(files.GetData(&text).is_err());
        ours.arrived(paths.map(Into::into).into());
        let list = files.GetData(&LIST)?;
        let drop = HDROP(list.u.hGlobal.0);
        assert_eq!(DragQueryFileW(drop, u32::MAX, None), 2);
        for (path, number) in paths.into_iter().zip(0..) {
            let mut name = [0; 64];
            let len = DragQueryFileW(drop, number, Some(&mut name)) as usize;
            assert_eq!(String::from_utf16(&name[..len])?, path);
        }
        // Success looks like an error to the crate.
        let _ = GlobalFree(Some(list.u.hGlobal));
        let nothing = Arc::<Delivery>::default();
        nothing.arrived(vec![]);
        let files: IDataObject = Files(nothing).into();
        assert!(files.GetData(&LIST).is_err());
    }
    Ok(())
}
