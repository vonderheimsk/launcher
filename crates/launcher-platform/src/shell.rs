//! File Explorer and the Recycle Bin.
use anyhow::{Context, Result, bail, ensure};
use launcher_core::i18n;
use std::{ffi::OsString, path::Path};
use windows::{
    Win32::{
        Foundation::E_ABORT,
        System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
            CoInitializeEx, CoUninitialize,
        },
        UI::{
            Shell::{
                FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation,
                IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
                IShellItem, SHCreateItemFromParsingName, ShellExecuteW,
                TSF_DELETE_RECYCLE_IF_POSSIBLE,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HRESULT, HSTRING, PCWSTR, Ref, implement, w},
};

pub trait Shell: Send + Sync {
    fn open(&self, folder: &Path) -> Result<()>;
    /// Never deletes for good. After an error the folder is where it was.
    fn recycle(&self, folder: &Path) -> Result<()>;
}

pub struct Explorer;

impl Shell for Explorer {
    fn open(&self, folder: &Path) -> Result<()> {
        // With the slash it cannot be taken for a program of the same name.
        let mut path = OsString::from(std::path::absolute(folder)?);
        path.push("\\");
        with_com(move || {
            let path = HSTRING::from(path.as_os_str());
            let none = PCWSTR::null();
            let opened =
                unsafe { ShellExecuteW(None, w!("open"), &path, none, none, SW_SHOWNORMAL) };
            ensure!(opened.0 as usize > 32, i18n::FOLDER_NOT_OPENED);
            Ok(())
        })
    }

    fn recycle(&self, folder: &Path) -> Result<()> {
        let path = std::path::absolute(folder)?;
        with_com(move || recycle(&path).context(i18n::NOT_RECYCLED))
    }
}

/// On a thread of its own, because COM settings belong to the thread.
fn with_com(run: impl FnOnce() -> Result<()> + Send) -> Result<()> {
    std::thread::scope(|scope| {
        let work = scope.spawn(|| {
            let mode = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
            unsafe { CoInitializeEx(None, mode) }.ok()?;
            let done = run();
            unsafe { CoUninitialize() };
            done
        });
        work.join()
            .unwrap_or_else(|_| bail!(i18n::TASK_INTERRUPTED))
    })
}

fn recycle(path: &Path) -> Result<()> {
    unsafe {
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        work.SetOperationFlags(
            FOF_NO_UI | FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let guard: IFileOperationProgressSink = OnlyRecycle.into();
        work.DeleteItem(&item, &guard)?;
        work.PerformOperations()?;
        ensure!(!work.GetAnyOperationsAborted()?.as_bool());
    }
    Ok(())
}

/// Windows falls back to deleting for good when the Recycle Bin cannot take something, and
/// tells it only here.
#[implement(IFileOperationProgressSink)]
struct OnlyRecycle;

type Answer = windows::core::Result<()>;
type Item<'a> = Ref<'a, IShellItem>;

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for OnlyRecycle_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Item) -> Answer {
        match flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 {
            0 => Err(E_ABORT.into()),
            _ => Ok(()),
        }
    }
    fn StartOperations(&self) -> Answer {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Answer {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> Answer {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Answer {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Answer {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Answer {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Answer {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Answer {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, _: Item, _: HRESULT, _: Item) -> Answer {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Answer {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Item,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Item,
    ) -> Answer {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Answer {
        Ok(())
    }
    fn ResetTimer(&self) -> Answer {
        Ok(())
    }
    fn PauseTimer(&self) -> Answer {
        Ok(())
    }
    fn ResumeTimer(&self) -> Answer {
        Ok(())
    }
}
