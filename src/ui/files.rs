use super::*;
use std::collections::{BTreeSet, HashMap, VecDeque};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Navigate {
    #[default]
    Open,
    Back,
    Forward,
}

pub(super) struct Listing {
    pub path: String,
    pub direction: Navigate,
    pub cached: bool,
    pub cancel: sftp::CancelFlag,
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct Snapshot {
    path: String,
    files: Arc<[RemoteEntry]>,
    time: Instant,
}

#[derive(Default)]
pub(super) struct DirectoryHistory {
    back: VecDeque<String>,
    forward: VecDeque<String>,
    cache: VecDeque<Snapshot>,
}

impl DirectoryHistory {
    pub fn target(&self, direction: Navigate) -> Option<&String> {
        match direction {
            Navigate::Back => self.back.back(),
            Navigate::Forward => self.forward.back(),
            Navigate::Open => None,
        }
    }

    // A cache hit is a completed navigation. Its network refresh must not move the cursor again.
    fn visit(&mut self, from: &str, direction: Navigate) {
        if from.is_empty() {
            return;
        }
        let stack = match direction {
            Navigate::Back => {
                self.back.pop_back();
                &mut self.forward
            }
            Navigate::Forward => {
                self.forward.pop_back();
                &mut self.back
            }
            Navigate::Open => {
                self.forward.clear();
                &mut self.back
            }
        };
        stack.push_back(from.to_owned());
        if stack.len() > 100 {
            stack.pop_front();
        }
    }

    pub fn invalidate(&mut self) {
        self.cache.clear();
    }

    fn save(&mut self, path: String, files: Arc<[RemoteEntry]>) {
        const MAX_ENTRIES: usize = 12000;
        self.cache
            .retain(|d| d.path != path && d.time.elapsed() < Duration::from_secs(120));
        if files.len() > MAX_ENTRIES {
            return;
        }
        self.cache.push_back(Snapshot {
            path,
            files,
            time: Instant::now(),
        });
        while self.cache.len() > 16
            || self.cache.iter().map(|d| d.files.len()).sum::<usize>() > MAX_ENTRIES
        {
            self.cache.pop_front();
        }
    }

    pub(super) fn get(&self, path: &str) -> Option<Arc<[RemoteEntry]>> {
        self.cache
            .iter()
            .find(|d| d.path == path && d.time.elapsed() < Duration::from_secs(120))
            .map(|d| d.files.clone())
    }
}

#[derive(Default)]
pub(super) struct Selection {
    pub indices: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
}

impl Selection {
    pub fn single(&mut self, index: usize) {
        self.indices.clear();
        self.indices.insert(index);
        self.cursor = Some(index);
        self.anchor = Some(index);
    }

    pub fn select(&mut self, index: usize, visible: &[usize], ctrl: bool, shift: bool) {
        if shift {
            let start = self.anchor.filter(|i| visible.contains(i)).unwrap_or(index);
            self.anchor = Some(start);
            if !ctrl {
                self.indices.clear();
            }
            let range = start.min(index)..=start.max(index);
            self.indices
                .extend(visible.iter().filter(|i| range.contains(*i)));
        } else if ctrl {
            if !self.indices.insert(index) {
                self.indices.remove(&index);
            }
            self.anchor = Some(index);
        } else {
            self.single(index);
        }
        self.cursor = Some(index);
    }

    pub fn all(&mut self, visible: &[usize]) {
        self.indices = visible.iter().copied().collect();
        self.anchor = visible.first().copied();
        self.cursor = visible.last().copied();
    }

    fn remap(&mut self, old: &[RemoteEntry], new: &[RemoteEntry]) {
        if self.cursor.is_none() && self.indices.is_empty() {
            return;
        }
        let paths: HashMap<_, _> = new.iter().enumerate().map(|(i, e)| (&e.path, i)).collect();
        let resolve = |i| {
            old.get(i)
                .and_then(|e: &RemoteEntry| paths.get(&e.path).copied())
        };
        self.indices = self.indices.iter().copied().filter_map(resolve).collect();
        self.anchor = self.anchor.and_then(resolve);
        self.cursor = self.cursor.and_then(resolve);
    }
}

impl Session {
    fn display(&mut self, path: String, files: Arc<[RemoteEntry]>, direction: Navigate) {
        if self.path != path {
            self.directories.visit(&self.path, direction);
            self.scroll = UniformListScrollHandle::new();
            self.selection = Selection::default();
        } else {
            self.selection.remap(&self.files, &files);
        }
        self.path = path;
        self.files = files;
    }

    pub fn begin_list(&mut self, path: &str, direction: Navigate) -> sftp::CancelFlag {
        self.seq += 1;
        self.fs_error = None;
        let snapshot = self.directories.get(path).filter(|_| path != self.path);
        let cached = snapshot.is_some();
        if let Some(files) = snapshot {
            self.display(path.into(), files, direction);
        }
        let cancel = sftp::new_cancel_flag();
        self.listing = Some(Listing {
            path: path.into(),
            direction: if cached { Navigate::Open } else { direction },
            cached,
            cancel: cancel.clone(),
        });
        cancel
    }

    pub fn finish_list(
        &mut self,
        seq: u64,
        result: Result<(String, Vec<RemoteEntry>), String>,
    ) -> bool {
        if seq != self.seq {
            return false;
        }
        let Some(list) = self.listing.take() else {
            return false;
        };
        let refresh = std::mem::take(&mut self.refresh_after_list);
        match result {
            Ok((path, files)) => {
                if self.home.is_empty() {
                    self.home = path.clone();
                    if self.cwd.is_empty() {
                        self.cwd = path.clone();
                    }
                }
                let files: Arc<[_]> = files.into();
                if !refresh {
                    self.directories.save(path.clone(), files.clone());
                    self.term.prediction.refresh_directory();
                }
                self.display(path, files, list.direction);
                refresh
            }
            Err(e) => {
                self.fs_error = Some((list.path.clone(), e, list.direction));
                false
            }
        }
    }
}

impl Rusth {
    pub(super) fn cancel_listing(&mut self, id: Id) {
        let Some(t) = self.tab(id) else { return };
        if t.listing.take().is_some() {
            t.seq += 1;
            t.refresh_after_list = false;
            self.note("已取消目录加载");
        }
    }

    pub(super) fn history(&mut self, id: Id, direction: Navigate) {
        if let Some(target) = self
            .get(id)
            .and_then(|s| s.directories.target(direction))
            .cloned()
        {
            self.navigate(id, target, direction);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Arc, BTreeSet, DirectoryHistory, Navigate, RemoteEntry, RemoteEntryKind, Selection,
    };

    #[test]
    fn filtered_range_ctrl_toggle_and_refresh_use_visible_paths() {
        let mut selection = Selection::default();
        let visible = [0, 2, 4];
        selection.single(4);
        selection.select(0, &visible, false, true);
        assert_eq!(selection.indices, BTreeSet::from(visible));
        selection.select(2, &visible, true, false);
        assert_eq!(selection.indices, BTreeSet::from([0, 4]));
        let entry = |i| RemoteEntry {
            name: format!("{i}"),
            path: format!("/{i}"),
            kind: RemoteEntryKind::File,
            is_symlink: false,
            size: 0,
            modified_at: None,
            permissions: String::new(),
        };
        let old = (0..5).map(entry).collect::<Vec<_>>();
        selection.remap(&old, &[entry(4), entry(2), entry(1)]);
        assert_eq!(selection.indices, BTreeSet::from([0]));
        assert_eq!(selection.cursor, Some(1));
    }

    #[test]
    fn directory_cache_and_history_have_independent_limits() {
        let mut dirs = DirectoryHistory::default();
        for i in 0..120 {
            let path = format!("/{i}");
            dirs.save(path.clone(), Arc::default());
            dirs.visit(&path, Navigate::Open);
        }
        assert_eq!(dirs.back.len(), 100);
        assert_eq!(dirs.cache.len(), 16);
        assert!(dirs.get("/0").is_none());
        dirs.visit("/120", Navigate::Back);
        assert_eq!(dirs.target(Navigate::Forward).unwrap(), "/120");
        dirs.invalidate();
        assert!(dirs.get("/119").is_none());
        assert_eq!(dirs.target(Navigate::Back).unwrap(), "/118");
        dirs.visit("/119", Navigate::Open);
        assert!(dirs.target(Navigate::Forward).is_none());
    }
}
