use std::{cmp::Ordering, collections::VecDeque};

use chrono::{DateTime, Local};

use crate::location::Location;

pub const ENTRY_LIMIT: usize = 10_000;
const HISTORY_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Link,
}

pub struct Entry {
    pub name: String,
    key: String,
    pub kind: Kind,
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

impl Entry {
    pub fn new(name: String, kind: Kind, size: u64, modified: Option<i64>) -> Self {
        Self {
            key: name.to_lowercase(),
            name,
            kind,
            size: (kind == Kind::File).then_some(size),
            modified,
        }
    }

    pub fn kind_label(&self) -> &str {
        match self.kind {
            Kind::Folder => "Folder",
            Kind::Link => "Link",
            Kind::File => match self.key.rsplit_once('.') {
                Some((base, ext)) if !base.is_empty() && !ext.is_empty() => ext,
                _ => "File",
            },
        }
    }

    pub fn date_label(&self) -> String {
        self.modified
            .and_then(|secs| DateTime::from_timestamp(secs, 0))
            .map(|dt| {
                dt.with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "—".to_owned())
    }
}

#[derive(Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub skipped: usize,
    pub truncated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Travel {
    Visit,
    Back,
    Forward,
    Up,
    Refresh,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Column {
    #[default]
    Name,
    Type,
    Size,
    Modified,
}

#[derive(Default)]
pub struct Browser {
    pub current: Option<Location>,
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
    pub listing: Listing,
    pub column: Column,
    pub descending: bool,
    pub filter: String,
    pub folders_only: bool,
    pub visible: Vec<usize>,
    pub visible_bytes: u64,
    pub selected: Option<usize>,
}

fn push(history: &mut VecDeque<Location>, location: Location) {
    if history.len() == HISTORY_LIMIT {
        history.pop_front();
    }
    history.push_back(location);
}

impl Browser {
    pub fn destination(&self, travel: Travel) -> Option<Location> {
        match travel {
            Travel::Back => self.back.back().cloned(),
            Travel::Forward => self.forward.back().cloned(),
            Travel::Up => self.current.as_ref()?.parent(),
            Travel::Refresh => self.current.clone(),
            Travel::Visit => None,
        }
    }

    // Only a successful listing commits history. Cancel, timeout and failure leave it intact.
    pub fn commit(&mut self, target: Location, travel: Travel, listing: Listing) {
        let mut select = None;
        if let Some(previous) = self.current.take() {
            if previous.same_folder(&target) {
                select = self.selected.map(|i| self.listing.entries[i].name.clone());
            } else {
                if previous.parent().is_some_and(|p| p.same_folder(&target)) {
                    select = Some(previous.label().to_string());
                }
                match travel {
                    Travel::Back => {
                        self.back.pop_back();
                        push(&mut self.forward, previous);
                    }
                    Travel::Forward => {
                        self.forward.pop_back();
                        push(&mut self.back, previous);
                    }
                    Travel::Visit | Travel::Up | Travel::Refresh => {
                        push(&mut self.back, previous);
                        self.forward.clear();
                    }
                }
                self.filter.clear();
                self.folders_only = false;
            }
        }
        self.current = Some(target);
        self.listing = listing;
        self.selected =
            select.and_then(|name| self.listing.entries.iter().position(|row| row.name == name));
        self.rebuild();
    }

    pub fn sort(&mut self, column: Column) {
        self.descending = if column == self.column {
            !self.descending
        } else {
            matches!(column, Column::Size | Column::Modified)
        };
        self.column = column;
        self.rebuild();
    }

    pub fn rebuild(&mut self) {
        let query = self.filter.to_lowercase();
        let rows = &self.listing.entries;
        self.visible.clear();
        self.visible_bytes = 0;
        for (i, row) in rows.iter().enumerate() {
            if (!self.folders_only || row.kind == Kind::Folder) && row.key.contains(&query) {
                self.visible.push(i);
                self.visible_bytes = self
                    .visible_bytes
                    .saturating_add(row.size.unwrap_or_default());
            }
        }
        self.visible.sort_unstable_by(|&a, &b| {
            let a = &rows[a];
            let b = &rows[b];
            let grouping = (b.kind == Kind::Folder).cmp(&(a.kind == Kind::Folder));
            if grouping != Ordering::Equal {
                return grouping;
            }
            let order = match self.column {
                Column::Name => a.key.cmp(&b.key),
                Column::Type => a.kind_label().cmp(b.kind_label()),
                Column::Size => a.size.cmp(&b.size),
                Column::Modified => a.modified.cmp(&b.modified),
            };
            let order = if self.descending {
                order.reverse()
            } else {
                order
            };
            order
                .then_with(|| a.key.cmp(&b.key))
                .then_with(|| a.name.cmp(&b.name))
        });
        if self.selected.is_some_and(|i| !self.visible.contains(&i)) {
            self.selected = None;
        }
    }

    pub fn selected_pos(&self) -> Option<usize> {
        let selected = self.selected?;
        self.visible.iter().position(|i| *i == selected)
    }

    pub fn step(&mut self, delta: isize) -> Option<usize> {
        let last = self.visible.len().checked_sub(1)?;
        let index = match self.selected_pos() {
            Some(i) => i.saturating_add_signed(delta).min(last),
            None if delta < 0 => last,
            None => 0,
        };
        self.selected = Some(self.visible[index]);
        Some(index)
    }

    pub fn selection(&self) -> Option<&Entry> {
        self.listing.entries.get(self.selected?)
    }

    pub fn selected_path(&self) -> Option<Location> {
        self.current.as_ref()?.child(&self.selection()?.name).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic() -> Listing {
        Listing {
            entries: vec![
                Entry::new("Résumé.txt".into(), Kind::File, 12, Some(15)),
                Entry::new("Paper.csv".into(), Kind::File, 2048, Some(1)),
                Entry::new("Team".into(), Kind::Folder, 100, None),
                Entry::new("other".into(), Kind::Link, 50, None),
            ],
            ..Listing::default()
        }
    }

    fn root() -> Location {
        Location::parse(r"\\office\Design").unwrap()
    }

    #[test]
    fn sort_filter_and_selection_use_full_names_not_display_strings() {
        let mut b = Browser::default();
        b.commit(root(), Travel::Visit, synthetic());
        assert_eq!(b.visible_bytes, 2060);
        assert_eq!(b.visible[0], 2);
        b.sort(Column::Size);
        assert_eq!(b.visible, [2, 1, 0, 3]);
        b.step(1);
        b.step(1);
        assert_eq!(
            b.selected_path().unwrap().as_str(),
            r"\\office\Design\Paper.csv"
        );
        b.sort(Column::Modified);
        assert_eq!(b.selected_pos(), Some(2));
        b.filter = "RÉSU".into();
        b.rebuild();
        assert_eq!(b.visible, [0]);
        assert_eq!(b.visible_bytes, 12);
        assert!(b.selected.is_none());
        b.folders_only = true;
        b.rebuild();
        assert_eq!(b.step(-1), None);
    }

    #[test]
    fn failed_back_does_not_advance_and_new_folder_discards_forward_branch() {
        let mut b = Browser::default();
        b.commit(root(), Travel::Visit, synthetic());
        let team = root().child("Team").unwrap();
        b.commit(team.clone(), Travel::Visit, Listing::default());
        let attempted = b.destination(Travel::Back).unwrap();
        assert_eq!(b.destination(Travel::Back).unwrap(), attempted);
        assert_eq!(b.current.as_ref(), Some(&team));
        assert!(b.destination(Travel::Forward).is_none());
        b.commit(attempted, Travel::Back, synthetic());
        assert_eq!(b.selected_path().as_ref(), Some(&team));
        assert_eq!(b.destination(Travel::Forward), Some(team));
        b.filter = "Te".into();
        b.commit(root(), Travel::Refresh, synthetic());
        assert_eq!(b.visible, [2]);
        assert!(b.selection().is_some());
        b.commit(
            Location::parse(r"M:\").unwrap(),
            Travel::Visit,
            Listing::default(),
        );
        assert!(b.filter.is_empty() && b.destination(Travel::Forward).is_none());
    }
}
