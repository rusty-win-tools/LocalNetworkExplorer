use anyhow::{Context, Result, bail, ensure};
use rusty_localnetworkexplorer_engine::{
    browser::{Browser, Column, Kind, Travel},
    location::{FAVORITE_LIMIT, Favorites, Location},
    worker::{Answer, Jobs, Request},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs::File,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    QueryDosDeviceW,
};

const PAGE: usize = 200;
const FAVORITES_BYTES: u64 = 1 << 20;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Filter {
    filter: String,
    folders: bool,
    sort: Option<String>,
    descending: bool,
    offset: Option<usize>,
}

#[derive(Default)]
pub struct Engine {
    browser: Browser,
    jobs: Jobs,
    serial: u64,
    version: u64,
    retry: Option<Request>,
    recent: VecDeque<Location>,
}

fn mapped(value: &str) -> Result<Location> {
    ensure!(
        matches!(value.as_bytes(), [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic()),
        r"Use a mapped Windows drive, such as Z:\Projects."
    );
    let location = Location::parse(value).map_err(anyhow::Error::msg)?;
    Ok(location)
}

fn address(r: &Value) -> Result<Location> {
    mapped(r["path"].as_str().context("Enter a mapped folder.")?)
}

fn decode_places(data: &[u8]) -> Result<Value> {
    ensure!(
        data.len() as u64 <= FAVORITES_BYTES,
        "Favorites file exceeds 1 MiB."
    );
    let paths: Vec<String> = serde_json::from_slice(data)
        .context("Choose a favorites JSON array of mapped folder addresses.")?;
    ensure!(
        (1..=FAVORITE_LIMIT).contains(&paths.len()),
        "Choose a file containing 1 to 64 favorites."
    );
    let mut items: Vec<Location> = Vec::new();
    for path in paths {
        let location = mapped(&path)?;
        ensure!(
            !items.iter().any(|old| old.same_folder(&location)),
            "Remove duplicate favorite addresses first."
        );
        items.push(location);
    }
    Ok(json!(
        items.iter().map(Location::as_str).collect::<Vec<_>>()
    ))
}

// Imported paths are just address drafts. Inspect only the one selected local
// file, never resolve its contents or silently replace the preview’s favorites.
fn review_places(r: &Value) -> Result<Value> {
    let paths = r["paths"]
        .as_array()
        .context("Choose one local favorites JSON file.")?;
    ensure!(paths.len() == 1, "Choose one local favorites JSON file.");
    let raw = paths[0].as_str().context("Choose a local file.")?;
    let path = Path::new(raw);
    ensure!(
        crate::store::local(path)
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "Select a local favorites JSON file. Drop mapped folders in Browse to fill the address."
    );
    mapped(raw)?;
    let drive = [
        u16::from(raw.as_bytes()[0].to_ascii_uppercase()),
        u16::from(b':'),
        0,
    ];
    let mut device = [0u16; 2048];
    let count =
        unsafe { QueryDosDeviceW(drive.as_ptr(), device.as_mut_ptr(), device.len() as u32) };
    ensure!(count > 0, "Cannot identify the selected drive.");
    let target = String::from_utf16(device.split(|unit| *unit == 0).next().unwrap_or_default())?;
    ensure!(
        target
            .strip_prefix(r"\Device\HarddiskVolume")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())),
        "Select a favorites file on a local disk."
    );
    let unsupported = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    let mut pins = Vec::new();
    let mut parents = path.ancestors().skip(1).collect::<Vec<_>>();
    parents.reverse();
    for parent in parents {
        let file = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(
                FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_NO_RECALL,
            )
            .open(parent)
            .context("Choose a local favorites file.")?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_dir() && meta.file_attributes() & unsupported == 0,
            "Choose an ordinary local folder without links or placeholders."
        );
        pins.push(file);
    }
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.file_attributes() & unsupported == 0
            && meta.len() <= FAVORITES_BYTES,
        "Choose an ordinary local JSON file of at most 1 MiB."
    );
    let mut data = Vec::new();
    file.take(FAVORITES_BYTES + 1).read_to_end(&mut data)?;
    decode_places(&data)
}

fn favorites(r: &Value) -> Result<Value> {
    let dir = crate::data_dir()?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("favorites.lock"))?;
    lock.try_lock().context("Favorites are busy. Try again.")?;
    let mut saved = Favorites::load(&dir);
    if let Some(reason) = saved.problem {
        bail!(reason)
    }
    if let Some(keep) = r["keep"].as_bool() {
        let location = address(r)?;
        if keep != saved.contains(&location) {
            saved
                .set(&dir, location, keep)
                .map_err(anyhow::Error::msg)?;
        }
    }
    Ok(json!(
        saved
            .items
            .iter()
            .filter(|item| item.letter().is_some())
            .map(Location::as_str)
            .collect::<Vec<_>>()
    ))
}

impl Engine {
    fn start(&mut self, request: Request) -> Result<Value> {
        self.jobs.start(request).map_err(anyhow::Error::msg)?;
        self.retry = None;
        self.serial += 1;
        Ok(json!(self.serial))
    }

    fn remember(&mut self, location: &Location) {
        self.recent.retain(|l| !l.same_folder(location));
        self.recent.push_front(location.clone());
        self.recent.truncate(20);
    }

    fn failure(&mut self, request: Request, message: &str) -> Value {
        let (action, target) = match &request {
            Request::Open(item, _) => ("Open folder", item.as_str()),
            Request::Reveal(item) => ("Show in Explorer", item.as_str()),
            Request::Drives => ("List mapped drives", ""),
        };
        let reason = if message.contains(r"\\server\share") {
            "That drive is not mapped to a network share. Choose Mapped drives to find an existing mapping."
        } else {
            message
        };
        let result = json!({"state":"failed","action":action,"target":target,"message":reason,
            "request":self.serial,"version":self.version});
        self.retry = Some(request);
        result
    }

    fn selection_id(&self, r: &Value) -> Result<Option<usize>> {
        ensure!(
            r["version"] == self.version,
            "The folder changed. Select an item again."
        );
        let id = r["id"].as_u64().map(usize::try_from).transpose()?;
        ensure!(
            id.is_none_or(|i| i < self.browser.listing.entries.len()),
            "Select an item in the current folder."
        );
        Ok(id)
    }

    fn select(&mut self, r: &Value) -> Result<()> {
        let id = self.selection_id(r)?;
        ensure!(
            id.is_none_or(|i| self.browser.visible.contains(&i)),
            "Select a visible item."
        );
        self.browser.selected = id;
        Ok(())
    }

    fn item(&mut self, r: &Value, reveal: bool) -> Result<Request> {
        self.select(r)?;
        let entry = self
            .browser
            .selection()
            .context("Select a folder or file first.")?;
        ensure!(
            entry.kind != Kind::Link,
            "Links can only be copied as paths."
        );
        let location = self
            .browser
            .selected_path()
            .context("Invalid folder item.")?;
        if reveal {
            return Ok(Request::Reveal(location));
        }
        ensure!(
            entry.kind == Kind::Folder,
            "Only folders can be opened. Files are never launched."
        );
        Ok(Request::Open(location, Travel::Visit))
    }

    fn listing(&self, offset: Option<usize>) -> Value {
        let b = &self.browser;
        let selected = b.selected_pos().unwrap_or_default();
        let start = offset
            .unwrap_or(selected)
            .min(b.visible.len().saturating_sub(1))
            / PAGE
            * PAGE;
        let rows = b
            .visible
            .iter()
            .skip(start)
            .take(PAGE)
            .map(|&id| {
                let item = &b.listing.entries[id];
                let kind = match item.kind {
                    Kind::Folder => "folder",
                    Kind::File => "file",
                    Kind::Link => "link",
                };
                json!({"id":id,"kind":kind,"name":item.name,"type":item.kind_label(),
                "size":item.size,"modified":item.date_label()})
            })
            .collect::<Vec<_>>();
        let sort = match b.column {
            Column::Name => "Name",
            Column::Type => "Type",
            Column::Size => "Size",
            Column::Modified => "Modified",
        };
        json!({
            "version":self.version,"path":b.current.as_ref().map(Location::as_str),
            "crumbs":b.current.as_ref().map(Location::crumbs).unwrap_or_default(),
            "back":b.destination(Travel::Back).is_some(),"forward":b.destination(Travel::Forward).is_some(),
            "up":b.destination(Travel::Up).is_some(),"selected":b.selected,
            "filter":b.filter,"folders":b.folders_only,"sort":sort,"descending":b.descending,
            "visible":b.visible.len(),"bytes":b.visible_bytes,"total":b.listing.entries.len(),
            "truncated":b.listing.truncated,"skipped":b.listing.skipped,
            "start":start,"page":PAGE,"rows":rows
        })
    }

    fn filter(&mut self, r: &Value) -> Result<Value> {
        let query = Filter::deserialize(r)?;
        // A superseded filter may have hidden the selection still visible in WinUI.
        let selection = self.selection_id(r)?;
        let b = &mut self.browser;
        ensure!(
            query.filter.encode_utf16().count() <= 255,
            "Use a shorter name filter."
        );
        let column = match query.sort.as_deref().unwrap_or("Name") {
            "Name" => Column::Name,
            "Type" => Column::Type,
            "Size" => Column::Size,
            "Modified" => Column::Modified,
            _ => bail!("Unknown sort column."),
        };
        b.filter = query.filter;
        b.folders_only = query.folders;
        b.column = column;
        b.descending = query.descending;
        b.selected = selection;
        b.rebuild();
        Ok(self.listing(query.offset))
    }

    fn poll(&mut self, r: &Value) -> Result<Value> {
        ensure!(r["request"] == self.serial, "This request was replaced.");
        if let Some((request, result)) = self.jobs.poll() {
            let answer = match result {
                Ok(item) => item,
                Err(message) => return Ok(self.failure(request, message)),
            };
            return match (request, answer) {
                (Request::Open(target, travel), Answer::Listing(listing)) => {
                    self.remember(&target);
                    self.browser.commit(target, travel, listing);
                    self.version += 1;
                    Ok(json!({"state":"folder","view":self.listing(None)}))
                }
                (Request::Drives, Answer::Drives(drives)) => Ok(json!({"state":"drives",
                    "drives":drives.iter().map(|d|json!({"root":d.root.as_str(),"remote":d.remote})).collect::<Vec<_>>() })),
                (Request::Reveal(_), Answer::Revealed) => Ok(json!({"state":"revealed"})),
                _ => bail!("Unexpected response. Please retry."),
            };
        }
        if let Some(active) = &self.jobs.active {
            Ok(json!({"state":"busy","seconds":active.elapsed().as_secs(),"count":active.count()}))
        } else {
            Ok(json!({"state":"idle"}))
        }
    }

    pub fn handle(&mut self, r: &Value) -> Result<Value> {
        match r["op"].as_str().context("Choose an action.")? {
            "draft" => {
                let inputs = r["paths"].as_array().context("Choose a mapped address.")?;
                ensure!(inputs.len() == 1, "Choose one mapped folder at a time.");
                let path = mapped(inputs[0].as_str().context("Choose a mapped folder.")?)?;
                Ok(json!(path.as_str()))
            }
            "recent" => Ok(json!(
                self.recent.iter().map(Location::as_str).collect::<Vec<_>>()
            )),
            "clearRecent" => {
                ensure!(
                    r["confirmed"] == true,
                    "Confirm clearing the recent folders."
                );
                self.recent.clear();
                Ok(Value::Null)
            }
            "retry" => {
                ensure!(
                    r["request"] == self.serial && r["version"] == self.version,
                    "The folder or request changed."
                );
                let request = self
                    .retry
                    .clone()
                    .context("There is no failed request to retry.")?;
                self.start(request)
            }
            "reviewFavorites" => review_places(r),
            "favorites" => favorites(r),
            "view" => Ok(self.listing(None)),
            "poll" => self.poll(r),
            "cancel" => {
                if r["request"] == self.serial {
                    self.jobs.cancel();
                    if r["version"].is_number() && r["version"] != self.version {
                        return Ok(self.listing(None));
                    }
                }
                Ok(Value::Null)
            }
            "drives" => self.start(Request::Drives),
            "open" => self.start(Request::Open(address(r)?, Travel::Visit)),
            "travel" => {
                self.select(r)?;
                let travel = match r["direction"].as_str() {
                    Some("back") => Travel::Back,
                    Some("forward") => Travel::Forward,
                    Some("up") => Travel::Up,
                    Some("refresh") => Travel::Refresh,
                    _ => bail!("Choose a navigation direction."),
                };
                let target = self
                    .browser
                    .destination(travel)
                    .context("That location is unavailable.")?;
                self.start(Request::Open(target, travel))
            }
            "enter" | "reveal" => {
                let request = self.item(r, r["op"] == "reveal")?;
                self.start(request)
            }
            "path" => {
                self.select(r)?;
                let path = self
                    .browser
                    .selected_path()
                    .or_else(|| self.browser.current.clone())
                    .context("Open a mapped folder first.")?;
                Ok(json!(path.as_str()))
            }
            "filter" => self.filter(r),
            "step" => {
                let delta = r["delta"].as_i64().context("Choose a direction.")?;
                ensure!(matches!(delta, -8 | -1 | 1 | 8), "Invalid selection step.");
                self.select(r)?;
                self.browser.step(delta as isize);
                Ok(self.listing(None))
            }
            _ => bail!("Unknown browsing command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_localnetworkexplorer_engine::browser::{Entry, Listing};

    fn synthetic() -> Engine {
        let mut engine = Engine::default();
        let mut listing = Listing::default();
        listing
            .entries
            .push(Entry::new("file.txt".into(), Kind::File, 23, None));
        listing
            .entries
            .push(Entry::new("link".into(), Kind::Link, 0, None));
        listing
            .entries
            .push(Entry::new("Folder".into(), Kind::Folder, 0, None));
        engine
            .browser
            .commit(mapped(r"z:\Share").unwrap(), Travel::Visit, listing);
        engine
    }

    #[test]
    fn unsafe_and_unmapped_syntax_never_starts_a_worker() {
        for path in [
            r"\\host\share",
            r"\\?\Z:\",
            r"M:\..\Other",
            r"Z:\a:stream",
            "Z:relative",
        ] {
            assert!(mapped(path).is_err());
        }
        let mut e = synthetic();
        assert!(e.item(&json!({"version":0,"id":1}), false).is_err());
        assert!(e.item(&json!({"version":0,"id":1}), true).is_err());
        assert!(e.item(&json!({"version":0,"id":0}), false).is_err());
        assert!(e.jobs.active.is_none());
    }

    #[test]
    fn filter_uses_original_ids_and_rejects_hidden_or_stale_selection() {
        let mut e = synthetic();
        let view = e
            .handle(&json!({"op":"filter","version":0,"filter":"FoL","folders":true}))
            .unwrap();
        assert_eq!(view["visible"], 1);
        assert_eq!(view["rows"][0]["id"], 2);
        assert_eq!(
            e.handle(&json!({"op":"path","version":0,"id":2})).unwrap(),
            r"Z:\Share\Folder"
        );
        for r in [
            json!({"op":"path","version":0,"id":0}),
            json!({"op":"path","version":1,"id":2}),
        ] {
            assert!(e.handle(&r).is_err());
        }
        let restored = e
            .filter(&json!({"version":0,"id":0,"filter":"fi"}))
            .unwrap();
        assert_eq!(restored["selected"], 0);
        assert_eq!(restored["visible"], 1);
    }

    #[test]
    fn snapshot_pages_are_bounded_and_keep_folders_first() {
        let mut e = synthetic();
        for i in 0..PAGE {
            e.browser
                .listing
                .entries
                .push(Entry::new(format!("{i}.txt"), Kind::File, 1, None));
        }
        let first = e
            .filter(&json!({"version":0,"sort":"Size","descending":true}))
            .unwrap();
        assert_eq!(first["rows"].as_array().unwrap().len(), PAGE);
        assert_eq!(first["rows"][0]["kind"], "folder");
        let last = e
            .filter(&json!({"version":0,"sort":"Size","descending":true,"offset":PAGE}))
            .unwrap();
        assert_eq!(last["rows"].as_array().unwrap().len(), 3);
        let crossed = e
            .handle(&json!({"op":"step","version":0,"id":first["rows"][PAGE-1]["id"],"delta":1}))
            .unwrap();
        assert_eq!(crossed["start"], PAGE);
        assert_eq!(crossed["selected"], last["rows"][0]["id"]);
    }

    #[test]
    fn handoff_is_one_lexical_address_not_a_folder_request() -> Result<()> {
        let mut e = synthetic();
        assert_eq!(
            e.handle(&json!({"op":"draft","paths":[r"z:\Reports\"]}))?,
            r"Z:\Reports"
        );
        for paths in [
            json!([]),
            json!([r"\\host\share"]),
            json!([r"Z:\One", r"Z:\Two"]),
            json!([r"Z:\..\Two"]),
        ] {
            assert!(e.handle(&json!({"op":"draft","paths":paths})).is_err());
        }
        assert!(e.jobs.active.is_none() && e.recent.is_empty());
        assert_eq!(e.listing(None)["path"], r"Z:\Share");
        Ok(())
    }

    #[test]
    fn imported_favorites_are_review_only_and_mixed_batches_fail_in_full() -> Result<()> {
        let mut engine = synthetic();
        let paths = [r"z:\Reports\", r"M:\Archive"];
        let path =
            std::env::current_dir()?.join(format!("fixture-{}-places.json", std::process::id()));
        serde_json::to_writer(File::create_new(&path)?, &paths)?;
        let result = engine.handle(&json!({"op":"reviewFavorites","paths":[path]}));
        std::fs::remove_file(path)?;
        assert_eq!(result?, json!([r"Z:\Reports", r"M:\Archive"]));
        for input in [
            json!([r"Z:\Reports", r"\\host\share\private"]),
            json!([r"Z:\Reports", r"z:\REPORTS"]),
            json!([r"Z:\Reports", r"Z:\..\other"]),
            json!(vec![r"Z:\Reports"; 65]),
        ] {
            assert!(decode_places(&serde_json::to_vec(&input)?).is_err());
        }
        assert!(decode_places(&vec![b' '; FAVORITES_BYTES as usize + 1]).is_err());
        assert!(engine.jobs.active.is_none() && engine.recent.is_empty());
        assert_eq!(engine.listing(None)["path"], r"Z:\Share");
        Ok(())
    }

    #[test]
    fn failures_do_not_commit_history_or_retry_after_navigation() -> Result<()> {
        let mut e = synthetic();
        for n in 0..25 {
            e.remember(&mapped(&format!(r"Z:\Folder{n}"))?);
        }
        e.remember(&mapped(r"z:\FOLDER6")?);
        let recent = e.handle(&json!({"op":"recent"}))?;
        assert_eq!(recent.as_array().unwrap().len(), 20);
        assert_eq!(recent[0], r"Z:\FOLDER6");
        let error = e.failure(
            Request::Open(mapped(r"Z:\Offline")?, Travel::Visit),
            "Unavailable",
        );
        assert_eq!(error["target"], r"Z:\Offline");
        assert!(
            e.handle(&json!({"op":"retry","request":0,"version":1}))
                .is_err()
        );
        assert_eq!(e.handle(&json!({"op":"recent"}))?, recent);
        assert!(e.jobs.active.is_none());
        Ok(())
    }
}
