use std::{
    fs, io,
    os::windows::{fs::MetadataExt, io::AsRawHandle},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, UNIX_EPOCH},
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_BAD_DEVICE, ERROR_BAD_NET_NAME, ERROR_BAD_NETPATH,
        ERROR_CONNECTION_UNAVAIL, ERROR_LOGON_FAILURE, ERROR_NO_NETWORK, ERROR_NOT_CONNECTED,
        ERROR_SUCCESS,
    },
    NetworkManagement::WNet::WNetGetConnectionW,
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetLogicalDriveStringsW},
    System::{
        Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
            CoUninitialize,
        },
        IO::CancelSynchronousIo,
    },
    UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName},
};

use crate::{
    browser::{ENTRY_LIMIT, Entry, Kind, Listing, Travel},
    location::{Location, Result},
};

pub const TIMEOUT: Duration = Duration::from_secs(15);
const LIMIT: usize = 3;
const CANCELED: &str = "Canceled.";
const DISCONNECTED: &str = "Windows reports this mapping is disconnected. Reconnect it in Windows or enter the exact shared folder path.";
const UNAVAILABLE: &str = "Windows could not reach that shared folder. Check the network, share name and address, then retry.";

pub struct Drive {
    pub root: Location,
    pub remote: Option<String>,
}

#[derive(Clone)]
pub enum Request {
    Drives,
    Open(Location, Travel),
    Reveal(Location),
}

pub enum Answer {
    Drives(Vec<Drive>),
    Listing(Listing),
    Revealed,
}

#[derive(Default)]
struct Progress {
    canceled: AtomicBool,
    count: AtomicUsize,
}

impl Progress {
    fn check(&self) -> Result<()> {
        if self.canceled.load(Ordering::Relaxed) {
            Err(CANCELED)
        } else {
            Ok(())
        }
    }
}

pub struct Job {
    pub request: Request,
    start: Instant,
    progress: Arc<Progress>,
    handle: JoinHandle<Result<Answer>>,
}

impl Job {
    pub fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    pub fn count(&self) -> usize {
        self.progress.count.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub struct Jobs {
    pub active: Option<Job>,
    retiring: Vec<JoinHandle<Result<Answer>>>,
}

impl Jobs {
    pub fn start(&mut self, request: Request) -> Result<()> {
        self.launch(request, perform)
    }

    fn launch(
        &mut self,
        request: Request,
        operation: impl FnOnce(&Request, &Progress) -> Result<Answer> + Send + 'static,
    ) -> Result<()> {
        self.retiring.retain(|handle| !handle.is_finished());
        if self.active.is_some() || self.retiring.len() >= LIMIT {
            return Err("Windows is still finishing earlier requests. Wait a moment, then retry.");
        }
        let progress = Arc::new(Progress::default());
        let worker_progress = progress.clone();
        let task = request.clone();
        let handle = thread::Builder::new()
            .name("Folder request".to_owned())
            .spawn(move || operation(&task, &worker_progress))
            .map_err(|_| "Could not start a folder request. Try again.")?;
        self.active = Some(Job {
            request,
            start: Instant::now(),
            progress,
            handle,
        });
        Ok(())
    }

    pub fn cancel(&mut self) -> Option<Request> {
        let job = self.active.take()?;
        job.progress.canceled.store(true, Ordering::Relaxed);
        // The handle stays owned until the worker exits. A redirector may ignore cancellation;
        // never join such a worker on the UI thread or accept its result for a new request.
        unsafe {
            CancelSynchronousIo(job.handle.as_raw_handle());
        }
        self.retiring.push(job.handle);
        Some(job.request)
    }

    pub fn poll(&mut self) -> Option<(Request, Result<Answer>)> {
        self.retiring.retain(|handle| !handle.is_finished());
        let job = self.active.as_ref()?;
        if job.handle.is_finished() {
            let job = self.active.take()?;
            let result = job.handle.join().unwrap_or(Err(
                "The folder request failed. Retry or choose another address.",
            ));
            Some((job.request, result))
        } else if job.elapsed() >= TIMEOUT {
            Some((
                self.cancel()?,
                Err(
                    "Windows did not respond within 15 seconds. Check your connection or retry later.",
                ),
            ))
        } else {
            None
        }
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn perform(request: &Request, progress: &Progress) -> Result<Answer> {
    progress.check()?;
    let target = match request {
        Request::Drives => return mapped_drives(progress).map(Answer::Drives),
        Request::Open(target, _) | Request::Reveal(target) => target,
    };
    if let Some(letter) = target.letter() {
        match mapping(letter)? {
            Mapping::Local => {
                return Err(
                    r"That drive is not mapped to a network share. Choose Mapped drives or enter \\server\share.",
                );
            }
            Mapping::Disconnected => return Err(DISCONNECTED),
            Mapping::Network(_) => {}
        }
    }
    progress.check()?;
    if matches!(request, Request::Reveal(_)) {
        reveal(target, progress)?;
        return Ok(Answer::Revealed);
    }
    let contents = fs::read_dir(target.as_str()).map_err(io_problem)?;
    let entries = contents.map(|item| item.map(entry));
    collect(target, entries, progress).map(Answer::Listing)
}

fn io_problem(error: io::Error) -> &'static str {
    match error.raw_os_error().map(|e| e as u32) {
        Some(ERROR_BAD_NET_NAME | ERROR_BAD_NETPATH | ERROR_NO_NETWORK) => UNAVAILABLE,
        Some(ERROR_ACCESS_DENIED | ERROR_LOGON_FAILURE) => {
            "Windows denied access. Check permissions or sign in through Windows, then retry."
        }
        _ if error.kind() == io::ErrorKind::NotFound => {
            "Folder not found. Check the address or refresh its parent."
        }
        _ if error.kind() == io::ErrorKind::NotADirectory => {
            "That address is a file. Enter the path to its folder instead."
        }
        _ => {
            "Windows couldn’t read the folder. Check the path, permissions and connection, then retry."
        }
    }
}

fn entry(item: fs::DirEntry) -> Option<Entry> {
    let name = item.file_name().into_string().ok()?;
    // Windows provides find-data metadata with each entry. Do not open files or follow links.
    let meta = item.metadata().ok()?;
    let kind = if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        Kind::Link
    } else if meta.is_dir() {
        Kind::Folder
    } else {
        Kind::File
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok());
    Some(Entry::new(name, kind, meta.len(), modified))
}

fn collect(
    folder: &Location,
    mut entries: impl Iterator<Item = io::Result<Option<Entry>>>,
    progress: &Progress,
) -> Result<Listing> {
    let mut listing = Listing::default();
    for index in 0..=ENTRY_LIMIT {
        progress.check()?;
        let Some(item) = entries.next() else {
            break;
        };
        let row = item.map_err(io_problem)?;
        if index == ENTRY_LIMIT {
            listing.truncated = true;
            break;
        }
        match row {
            Some(row) if folder.child(&row.name).is_ok() => listing.entries.push(row),
            _ => listing.skipped += 1,
        }
        progress.count.store(index + 1, Ordering::Relaxed);
    }
    Ok(listing)
}

enum Mapping {
    Network(String),
    Disconnected,
    Local,
}

fn mapping(letter: char) -> Result<Mapping> {
    let local = [letter as u16, b':' as u16, 0];
    let mut target = vec![0u16; 32768];
    let mut len = target.len() as u32;
    // Query the existing local redirection only. No provider enumeration or connection call.
    let status = unsafe { WNetGetConnectionW(local.as_ptr(), target.as_mut_ptr(), &mut len) };
    match status {
        ERROR_SUCCESS => {
            let end = target.iter().position(|&u| u == 0).ok_or(UNAVAILABLE)?;
            let path = String::from_utf16(&target[..end]).map_err(|_| UNAVAILABLE)?;
            Ok(Mapping::Network(path))
        }
        ERROR_CONNECTION_UNAVAIL => Ok(Mapping::Disconnected),
        ERROR_NOT_CONNECTED | ERROR_BAD_DEVICE => Ok(Mapping::Local),
        ERROR_NO_NETWORK => Err(UNAVAILABLE),
        _ => Err("Windows could not report this drive mapping. Check it in File Explorer."),
    }
}

fn mapped_drives(progress: &Progress) -> Result<Vec<Drive>> {
    let mut names = [0u16; 26 * 4 + 1];
    // A Windows drive root is a letter, colon, backslash and NUL. The list has a second NUL.
    let n = unsafe { GetLogicalDriveStringsW(names.len() as u32, names.as_mut_ptr()) } as usize;
    if n == 0 || n >= names.len() {
        return Err("Could not read the Windows drive list. Try again.");
    }
    drive_list(&names[..n], progress, mapping)
}

fn drive_list(
    names: &[u16],
    progress: &Progress,
    mut lookup: impl FnMut(char) -> Result<Mapping>,
) -> Result<Vec<Drive>> {
    let mut drives = Vec::new();
    for units in names.split(|u| *u == 0).filter(|s| s.len() == 3) {
        progress.check()?;
        let Ok(path) = String::from_utf16(units) else {
            continue;
        };
        let Ok(root) = Location::parse(&path) else {
            continue;
        };
        let Some(letter) = root.letter() else {
            continue;
        };
        let remote = match lookup(letter)? {
            Mapping::Local => continue,
            Mapping::Network(path) => Some(path),
            Mapping::Disconnected => None,
        };
        drives.push(Drive { root, remote });
    }
    Ok(drives)
}

fn reveal(target: &Location, progress: &Progress) -> Result<()> {
    if target.is_root() {
        return Err("Select an item inside the shared folder first.");
    }
    let name: Vec<u16> = target.as_str().encode_utf16().chain([0]).collect();
    // The absolute PIDL with zero children selects this item in its parent. Nothing is executed.
    // The worker owns the COM apartment and frees the shell-allocated PIDL before leaving it.
    let shown = unsafe {
        let flags = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
        if CoInitializeEx(null(), flags) < 0 {
            return Err("Could not initialize Windows Explorer. Please retry.");
        }
        let mut item = null_mut();
        let parsed = SHParseDisplayName(name.as_ptr(), null_mut(), &mut item, 0, null_mut());
        let ok = parsed >= 0
            && !item.is_null()
            && progress.check().is_ok()
            && SHOpenFolderAndSelectItems(item, 0, null(), 0) >= 0;
        CoTaskMemFree(item.cast());
        CoUninitialize();
        ok
    };
    if shown {
        Ok(())
    } else {
        Err("Explorer could not select the item. Refresh the folder and retry.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn synthetic(name: &str) -> io::Result<Option<Entry>> {
        Ok(Some(Entry::new(name.to_owned(), Kind::File, 42, None)))
    }

    #[test]
    fn only_assigned_network_letters_are_listed_including_disconnected_mappings() {
        let names: Vec<_> = "C:\\\0M:\\\0Z:\\\0\0".encode_utf16().collect();
        let mut visited = String::new();
        let drives = drive_list(&names, &Progress::default(), |letter| {
            visited.push(letter);
            Ok(match letter {
                'M' => Mapping::Network(r"\\files\design".to_owned()),
                'Z' => Mapping::Disconnected,
                _ => Mapping::Local,
            })
        })
        .unwrap();
        assert_eq!(visited, "CMZ");
        assert_eq!(drives.len(), 2);
        assert_eq!(drives[0].root.as_str(), r"M:\");
        assert_eq!(drives[0].remote.as_deref(), Some(r"\\files\design"));
        assert_eq!(drives[1].root.as_str(), r"Z:\");
        assert!(drives[1].remote.is_none());
    }

    #[test]
    fn bounded_folder_read_skips_unsupported_names_but_reports_interruptions() {
        let dir = Location::parse(r"\\files\archive").unwrap();
        let progress = Progress::default();
        let inputs = [
            synthetic("a.txt"),
            Ok(None),
            synthetic(r"..\escape"),
            synthetic("b.txt"),
        ];
        let list = collect(&dir, inputs.into_iter(), &progress).unwrap();
        assert_eq!((list.entries.len(), list.skipped), (2, 2));
        let inputs = [
            synthetic("a"),
            Err(io::Error::from_raw_os_error(ERROR_BAD_NETPATH as i32)),
        ];
        assert!(matches!(
            collect(&dir, inputs.into_iter(), &progress),
            Err(UNAVAILABLE)
        ));
        let list = collect(&dir, std::iter::repeat_with(|| synthetic("x")), &progress).unwrap();
        assert!(list.truncated);
        assert_eq!(list.entries.len(), ENTRY_LIMIT);
    }

    #[test]
    fn timed_out_work_cannot_replace_a_later_result() {
        let mut jobs = Jobs::default();
        let (tx, rx) = mpsc::channel();
        jobs.launch(Request::Drives, move |_, state| {
            let _ = rx.recv_timeout(Duration::from_secs(3));
            state.check()?;
            Ok(Answer::Revealed)
        })
        .unwrap();
        jobs.active.as_mut().unwrap().start -= TIMEOUT;
        assert!(matches!(jobs.poll(), Some((_, Err(_)))));
        jobs.launch(Request::Drives, |_, _| Ok(Answer::Drives(Vec::new())))
            .unwrap();
        let _ = tx.send(());
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some((_, result)) = jobs.poll() {
                assert!(matches!(result, Ok(Answer::Drives(_))));
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(jobs.poll().is_none());
    }
}
