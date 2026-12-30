use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetSaveFileNameW, OFN_DONTADDTORECENT, OFN_NOCHANGEDIR,
                OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            Shell::{
                FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
                SIGDN_FILESYSPATH,
            },
        },
    },
    core::{PCWSTR, PWSTR, w},
};

pub fn choose_folder(owner: usize) -> Result<Option<PathBuf>, String> {
    // The COM dialog and its returned Shell string remain on this apartment thread.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(display)?;
    let _apartment = ComApartment;
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(display)?;
    unsafe {
        dialog
            .SetOptions(
                dialog.GetOptions().map_err(display)? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM,
            )
            .map_err(display)?;
        dialog
            .SetTitle(w!("Open a project folder"))
            .map_err(display)?;
        if let Err(error) = dialog.Show(Some(HWND(owner as *mut _))) {
            return if error.code().0 as u32 == 0x800704c7 {
                Ok(None)
            } else {
                Err(display(error))
            };
        }
        let item = dialog.GetResult().map_err(display)?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(display)?;
        let folder = path
            .to_string()
            .map(PathBuf::from)
            .map_err(|error| error.to_string());
        CoTaskMemFree(Some(path.0.cast()));
        folder.map(Some)
    }
}

pub fn save_as(owner: usize, name: &str) -> Result<Option<PathBuf>, String> {
    let filter: Vec<u16> = "All files\0*.*\0\0".encode_utf16().collect();
    let mut path = vec![0u16; 32_768];
    for (destination, value) in path.iter_mut().zip(name.encode_utf16().take(220)) {
        *destination = value;
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrTitle: w!("Save file as"),
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        Flags: OFN_DONTADDTORECENT | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    // The Windows dialog borrows the filter and UTF-16 result buffers until it returns.
    if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        let code = unsafe { CommDlgExtendedError() }.0;
        return if code == 0 {
            Ok(None)
        } else {
            Err(format!("Could not open Save As ({code})"))
        };
    }
    let end = path
        .iter()
        .position(|unit| *unit == 0)
        .ok_or("Invalid export path")?;
    Ok(Some(PathBuf::from(OsString::from_wide(&path[..end]))))
}

struct ComApartment;
impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn display(error: windows::core::Error) -> String {
    format!("Windows file picker: {error}")
}
