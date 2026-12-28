//! Reveal a download in the presented Explorer tab, without navigating an
//! unrelated tab. A successful shell request alone doesn't guarantee this.
use std::{io, path::PathBuf, thread, time::Duration};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            CoUninitialize, IServiceProvider,
        },
        UI::{
            Shell::{
                Common::ITEMIDLIST, IFolderView2, ILFindLastID, ILIsEqual, IPersistFolder2,
                IShellBrowser, IShellItem, IShellView, IShellWindows, SHCreateItemFromIDList,
                SHCreateItemFromParsingName, SHGetIDListFromObject, SHOpenFolderAndSelectItems,
                SICHINT_CANONICAL, SICHINT_TEST_FILESYSPATH_IF_NOT_EQUAL, SID_STopLevelBrowser,
                SVSI_DESELECTOTHERS, SVSI_ENSUREVISIBLE, SVSI_FOCUSED, SVSI_SELECT, ShellExecuteW,
                ShellWindows,
            },
            WindowsAndMessaging::{
                FindWindowExW, GA_ROOT, GetAncestor, GetForegroundWindow, IsChild, IsIconic,
                IsWindowVisible, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindowAsync,
            },
        },
    },
    core::{HSTRING, Interface, Result, w},
};

pub(super) async fn dispatch(
    target: impl FnOnce() -> io::Result<(PathBuf, bool)> + Send + 'static,
) -> io::Result<()> {
    // GPUI and the runtime pool may already have different COM apartments.
    let (send, recv) = tokio::sync::oneshot::channel();
    thread::Builder::new()
        .name("onesdm-reveal".into())
        .spawn(move || {
            let _ = send.send(target().and_then(|(path, select)| {
                let _com = Com::start().map_err(io::Error::other)?;
                let directory = if select {
                    path.parent().unwrap_or(&path)
                } else {
                    &path
                };
                Location::resolve(&path, select)
                    .map_err(io::Error::other)?
                    .show(directory)
            }));
        })?;
    recv.await.map_err(io::Error::other)?
}

struct Com;
impl Com {
    fn start() -> Result<Self> {
        // SAFETY: each worker initializes once and balances both S_OK and S_FALSE.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Id(*mut ITEMIDLIST);
impl Id {
    fn of(item: &IShellItem) -> Result<Self> {
        // SAFETY: the Shell returns a new task-allocator-owned absolute PIDL.
        unsafe { SHGetIDListFromObject(item).map(Self) }
    }

    fn matches(&self, other: &Self) -> bool {
        if self.0.is_null() || other.0.is_null() {
            return false;
        }
        // The Downloads known folder and its drive path can have different
        // namespace roots, even for the selected child of the same folder.
        unsafe {
            if ILIsEqual(self.0, other.0).as_bool() {
                return true;
            }
            let (Ok(left), Ok(right)) = (
                SHCreateItemFromIDList::<IShellItem>(self.0),
                SHCreateItemFromIDList::<IShellItem>(other.0),
            ) else {
                return false;
            };
            let hints = SICHINT_CANONICAL.0 | SICHINT_TEST_FILESYSPATH_IF_NOT_EQUAL.0;
            matches!(left.Compare(&right, hints as u32), Ok(0))
        }
    }
}
impl Drop for Id {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

struct Location {
    folder: Id,
    file: Option<Id>,
}

impl Location {
    fn resolve(path: &std::path::Path, select: bool) -> Result<Self> {
        // SAFETY: the path has already been made absolute and checked on disk.
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let (folder, file) = if select {
                (Id::of(&item.GetParent()?)?, Some(Id::of(&item)?))
            } else {
                (Id::of(&item)?, None)
            };
            if folder.0.is_null() || file.as_ref().is_some_and(|v| v.0.is_null()) {
                return Err(windows::core::Error::empty());
            }
            Ok(Self { folder, file })
        }
    }

    fn open(&self, directory: &std::path::Path) -> io::Result<()> {
        // A normal "open" can foreground a frame with the wrong tab active.
        // Ask specifically for a new window only when no presented view matches.
        unsafe {
            let launched = ShellExecuteW(
                None,
                w!("opennewwindow"),
                &HSTRING::from(directory),
                None,
                None,
                SW_SHOWNORMAL,
            );
            if launched.0 as isize > 32 {
                return Ok(());
            }
            // Older or alternative shells may not expose the window verb.
            if let Some(file) = &self.file {
                return SHOpenFolderAndSelectItems(self.folder.0, Some(&[ILFindLastID(file.0)]), 0)
                    .map_err(io::Error::other);
            }
        }
        super::open_path(directory)
    }

    fn show(&self, directory: &std::path::Path) -> io::Result<()> {
        // SAFETY: the entire enumeration and all interfaces stay on this STA.
        let shell: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }
            .map_err(io::Error::other)?;
        let mut requested = false;
        for delay in [0, 50, 100, 150, 250, 350, 500, 650, 900] {
            thread::sleep(Duration::from_millis(delay));
            for index in 0..unsafe { shell.Count() }.unwrap_or(0) {
                let Ok(view) = self.lookup(&shell, index) else {
                    continue;
                };
                let Some(frame) = presented_frame(&view) else {
                    continue;
                };
                // A view still loading or a foreground restriction must not
                // cause a second Explorer window to be created.
                requested = true;
                // Leave the right item selected even if Windows declines a
                // foreground transfer, e.g. after the user switches apps.
                if self.select(&view).is_ok() && presented_frame(&view) == Some(frame) {
                    activate(frame)?;
                    if presented_frame(&view) == Some(frame) && self.verify_selection(&view).is_ok()
                    {
                        return Ok(());
                    }
                }
            }
            if !requested {
                self.open(directory)?;
                requested = true;
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Explorer did not show the requested item",
        ))
    }

    fn lookup(&self, shell: &IShellWindows, index: i32) -> Result<IShellView> {
        // SAFETY: lookup can race tab closure. Only use successful COM results.
        unsafe {
            let services: IServiceProvider = shell.Item(&index.into())?.cast()?;
            let browser: IShellBrowser = services.QueryService(&SID_STopLevelBrowser)?;
            let view = browser.QueryActiveShellView()?;
            let folder: IPersistFolder2 = view.cast::<IFolderView2>()?.GetFolder()?;
            if !self.folder.matches(&Id(folder.GetCurFolder()?)) {
                return Err(windows::core::Error::empty());
            }
            Ok(view)
        }
    }

    fn select(&self, view: &IShellView) -> Result<()> {
        // SAFETY: the relative child is borrowed from our file PIDL.
        unsafe {
            if let Some(file) = &self.file {
                let flags =
                    SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_SELECT.0 | SVSI_FOCUSED.0;
                view.SelectItem(ILFindLastID(file.0), flags as u32)?;
            }
        }
        self.verify_selection(view)
    }

    fn verify_selection(&self, view: &IShellView) -> Result<()> {
        unsafe {
            if let Some(file) = &self.file {
                let selected = view.cast::<IFolderView2>()?.GetSelection(false)?;
                if selected.GetCount()? != 1 || !file.matches(&Id::of(&selected.GetItemAt(0)?)?) {
                    return Err(windows::core::Error::empty());
                }
            }
        }
        Ok(())
    }
}

fn activate(frame: HWND) -> io::Result<()> {
    unsafe {
        if IsIconic(frame).as_bool() {
            let _ = ShowWindowAsync(frame, SW_RESTORE);
        }
        if GetForegroundWindow() != frame {
            let _ = SetForegroundWindow(frame);
        }
        // Activation crosses input queues and may complete asynchronously.
        for _ in 0..10 {
            if GetForegroundWindow() == frame && !IsIconic(frame).as_bool() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    Err(io::Error::other("Explorer did not enter the foreground"))
}

fn presented_frame(view: &IShellView) -> Option<HWND> {
    // Windows 11 can report WS_VISIBLE for several tab views. Only the top
    // ShellTabWindowClass hosts the current one. Classic Explorer has no tabs.
    unsafe {
        let hwnd = view.GetWindow().ok()?;
        let root = GetAncestor(hwnd, GA_ROOT);
        if root.0.is_null() || !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        if let Ok(top) = FindWindowExW(Some(root), None, w!("ShellTabWindowClass"), None)
            && !IsChild(top, hwnd).as_bool()
        {
            return None;
        }
        Some(root)
    }
}

#[cfg(test)]
pub(super) fn assert_presented(path: &std::path::Path) {
    let _com = Com::start().unwrap();
    let target = Location::resolve(path, true).unwrap();
    let shell: IShellWindows =
        unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).unwrap() };
    let front = unsafe { GetForegroundWindow() };
    assert!((0..unsafe { shell.Count().unwrap() }).any(|index| {
        target.lookup(&shell, index).is_ok_and(|view| {
            presented_frame(&view) == Some(front) && target.verify_selection(&view).is_ok()
        })
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_downloads_matches_its_filesystem_path() {
        use windows::Win32::UI::Shell::{
            FOLDERID_Downloads, SHGetKnownFolderIDList, SIGDN_FILESYSPATH,
        };
        let _com = Com::start().unwrap();
        unsafe {
            let known = Id(SHGetKnownFolderIDList(&FOLDERID_Downloads, 0, None).unwrap());
            let item: IShellItem = SHCreateItemFromIDList(known.0).unwrap();
            let path = item.GetDisplayName(SIGDN_FILESYSPATH).unwrap();
            let normal: Result<IShellItem> = SHCreateItemFromParsingName(path, None);
            CoTaskMemFree(Some(path.0.cast()));
            assert!(known.matches(&Id::of(&normal.unwrap()).unwrap()));
        }
    }

    #[test]
    fn resolves_exact_file_and_parent_without_opening_explorer() {
        let _com = Com::start().unwrap();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("下载 #1, test");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("A+B (2).mkv");
        let sibling = dir.join("A+B.mkv");
        std::fs::write(&path, b"one").unwrap();
        std::fs::write(&sibling, b"two").unwrap();
        let reveal = Location::resolve(&path, true).unwrap();
        let folder = Location::resolve(&dir, false).unwrap();
        assert!(folder.file.is_none());
        assert!(folder.folder.matches(&reveal.folder));
        let other = Location::resolve(&sibling, true).unwrap();
        assert!(!reveal.file.unwrap().matches(&other.file.unwrap()));
    }
}
