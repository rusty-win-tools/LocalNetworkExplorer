use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

pub const PATH_LIMIT: usize = 4096;
pub const FAVORITE_LIMIT: usize = 64;
const FILE_LIMIT: u64 = 1024 * 1024;
const EXPECTED: &str = r"Enter a full shared folder (\\server\share) or a mapped drive (Z:\).";
const INVALID: &str =
    "Use ordinary Windows names without wildcards, reserved devices, . or .. components.";
const BAD_FILE: &str = "The favorites file is invalid. Restore or rename favorites.json in the app data folder, then reload. It has not been overwritten.";
pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Location {
    path: String,
    root: usize,
}

fn component(value: &str) -> bool {
    if value.is_empty() || value.ends_with([' ', '.']) || value.encode_utf16().count() > 255
        || value.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return false;
    }
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|s| {
            matches!(
                s,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

impl Location {
    // Purely lexical: parsing, favorites and breadcrumbs never resolve a path.
    pub fn parse(value: &str) -> Result<Self> {
        if value.encode_utf16().count() > PATH_LIMIT {
            return Err("Paths are limited to 4,096 UTF-16 units.");
        }
        let (mut path, root) = if let Some(unc) = value.strip_prefix(r"\\") {
            let mut parts = unc.split('\\');
            let host = parts.next().unwrap_or_default();
            let share = parts.next().filter(|s| !s.is_empty()).ok_or(EXPECTED)?;
            if !component(host)
                || !host.split('.').all(|label| {
                    !label.is_empty()
                        && label
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
                })
                || !component(share)
                || matches!(
                    share.to_ascii_uppercase().as_str(),
                    "PIPE" | "IPC$" | "MAILSLOT" | "GLOBALROOT"
                )
            {
                return Err(EXPECTED);
            }
            (value.to_owned(), 3 + host.len() + share.len())
        } else if matches!(value.as_bytes(), [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic())
        {
            let mut text = value.to_owned();
            text[..1].make_ascii_uppercase();
            (text, 3)
        } else {
            return Err(EXPECTED);
        };
        if path.len() > root && path.ends_with('\\') {
            if path.ends_with(r"\\") {
                return Err(INVALID);
            }
            path.pop();
        }
        let location = Self { path, root };
        if !location.is_root() {
            let offset = if location.letter().is_some() {
                root
            } else {
                root + 1
            };
            if !location.path[offset..].split('\\').all(component) {
                return Err(INVALID);
            }
        }
        Ok(location)
    }

    pub fn as_str(&self) -> &str {
        &self.path
    }

    pub fn letter(&self) -> Option<char> {
        (self.root == 3).then(|| self.path.as_bytes()[0] as char)
    }

    pub fn is_root(&self) -> bool {
        self.root == self.path.len()
    }

    pub fn label(&self) -> &str {
        if self.is_root() {
            &self.path
        } else {
            self.path.rsplit('\\').next().unwrap()
        }
    }

    pub fn child(&self, name: &str) -> Result<Self> {
        if !component(name) {
            return Err(INVALID);
        }
        let mut path = self.path.clone();
        if !path.ends_with('\\') {
            path.push('\\');
        }
        path.push_str(name);
        if path.encode_utf16().count() > PATH_LIMIT {
            return Err("This item’s full path is longer than the supported limit.");
        }
        Ok(Self {
            path,
            root: self.root,
        })
    }

    pub fn parent(&self) -> Option<Self> {
        if self.is_root() {
            return None;
        }
        let end = self.path.rfind('\\')?.max(self.root);
        Some(Self {
            path: self.path[..end].to_owned(),
            root: self.root,
        })
    }

    pub fn crumbs(&self) -> Vec<(&str, &str)> {
        let root = &self.path[..self.root];
        let mut crumbs = vec![(root, root)];
        let mut end = self.root;
        for part in self.path[self.root..].split('\\').filter(|s| !s.is_empty()) {
            if self.path.as_bytes()[end] == b'\\' {
                end += 1;
            }
            end += part.len();
            crumbs.push((part, &self.path[..end]));
        }
        crumbs
    }

    pub fn same_folder(&self, other: &Self) -> bool {
        self.path.to_lowercase() == other.path.to_lowercase()
    }
}

#[derive(Default)]
pub struct Favorites {
    pub items: Vec<Location>,
    pub problem: Option<&'static str>,
}

impl Favorites {
    pub fn load(dir: &Path) -> Self {
        let read = || {
            let mut bytes = Vec::new();
            match File::open(dir.join("favorites.json")) {
                Ok(file) => file
                    .take(FILE_LIMIT + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| BAD_FILE)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(_) => {
                    return Err(
                        "Could not read favorites.json. Check local file permissions and reload.",
                    );
                }
            };
            Self::decode(&bytes)
        };
        match read() {
            Ok(items) => Self {
                items,
                problem: None,
            },
            Err(reason) => Self {
                items: Vec::new(),
                problem: Some(reason),
            },
        }
    }

    fn decode(bytes: &[u8]) -> Result<Vec<Location>> {
        if bytes.len() as u64 > FILE_LIMIT {
            return Err(BAD_FILE);
        }
        let paths: Vec<String> = serde_json::from_slice(bytes).map_err(|_| BAD_FILE)?;
        if paths.len() > FAVORITE_LIMIT {
            return Err(BAD_FILE);
        }
        paths
            .iter()
            .map(|s| Location::parse(s).map_err(|_| BAD_FILE))
            .collect()
    }

    pub fn contains(&self, item: &Location) -> bool {
        self.items.iter().any(|l| l.same_folder(item))
    }

    pub fn set(&mut self, dir: &Path, item: Location, keep: bool) -> Result<()> {
        if let Some(reason) = self.problem {
            return Err(reason);
        }
        let mut next = self.items.clone();
        next.retain(|l| !l.same_folder(&item));
        if keep {
            if next.len() >= FAVORITE_LIMIT {
                return Err("You already have 64 favorites. Remove one to add another.");
            }
            next.push(item);
        }
        let paths: Vec<_> = next.iter().map(Location::as_str).collect();
        let json = serde_json::to_vec(&paths).map_err(|_| BAD_FILE)?;
        pulse_ui::save(&dir.join("favorites.json"), json).map_err(
            |_| "Could not save favorites. Check local permissions and free space, then retry.",
        )?;
        self.items = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_breadcrumbs_stop_at_share_or_mapped_drive() {
        let folder = Location::parse(r"\\files\Design files\Québec\日本語\").unwrap();
        assert_eq!(
            folder.crumbs(),
            [
                (r"\\files\Design files", r"\\files\Design files"),
                ("Québec", r"\\files\Design files\Québec"),
                ("日本語", r"\\files\Design files\Québec\日本語"),
            ]
        );
        let share = folder.parent().unwrap().parent().unwrap();
        assert!(share.parent().is_none());
        assert_eq!(share.child("Québec").unwrap(), folder.parent().unwrap());
        let drive = Location::parse(r"z:\one\two").unwrap();
        assert_eq!(
            drive.crumbs(),
            [(r"Z:\", r"Z:\"), ("one", r"Z:\one"), ("two", r"Z:\one\two")]
        );
        assert_eq!(drive.parent().unwrap().parent().unwrap().as_str(), r"Z:\");
    }

    #[test]
    fn no_server_roots_devices_wildcards_or_relative_components() {
        for invalid in [
            "",
            r"\\server",
            r"\\server\",
            r"\\server\\x",
            r"\\.\pipe\example",
            r"\\?\UNC\host\share",
            r"\\host\ipc$\data",
            r"\\host\pipe",
            r"\\user@host\share",
            r"\\host\share\..",
            r"\\host\share\.",
            r"\\host\share\*.txt",
            r"\\host\share\NUL.txt",
            r"\\host\share\file:stream",
            r"Z:foo",
            r"Z:\\",
            r"Z:\new. ",
            r"\\host\share\sub\\",
            "Z:\\foo\0bar",
            "Z:\\abc\u{202e}txt",
            "https://server/share",
            "file://server/share",
        ] {
            assert!(Location::parse(invalid).is_err(), "Accepted {invalid:?}");
        }
        let folder = Location::parse(r"\\host\share").unwrap();
        for bad in [
            r"..\other",
            r"\\another\share",
            r"C:\temp",
            "LPT1",
            "file?.txt",
        ] {
            assert!(folder.child(bad).is_err());
        }
    }

    #[test]
    fn saved_paths_are_validated_without_resolving_them() {
        let paths = [r"\\dept\team\Research", r"Z:\Art"];
        let items = Favorites::decode(&serde_json::to_vec(&paths).unwrap()).unwrap();
        let favorites = Favorites {
            items,
            problem: None,
        };
        assert!(favorites.contains(&Location::parse(r"\\DEPT\team\research\").unwrap()));
        for bytes in [
            b"{broken".to_vec(),
            serde_json::to_vec(&[r"\\dept"]).unwrap(),
            serde_json::to_vec(&vec![r"X:\"; FAVORITE_LIMIT + 1]).unwrap(),
        ] {
            assert!(Favorites::decode(&bytes).is_err());
        }
    }
}
