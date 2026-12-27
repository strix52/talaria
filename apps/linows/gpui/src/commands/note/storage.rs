use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

pub const LIMIT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NoteId(u8);

impl NoteId {
    fn slot(self) -> usize {
        usize::from(self.0 - 1)
    }
}

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("notes"),
        }
    }

    fn path(&self, id: NoteId) -> PathBuf {
        self.dir.join(format!("{}.txt", id.0))
    }

    fn ids() -> impl Iterator<Item = NoteId> {
        (1..=LIMIT as u8).map(NoteId)
    }

    pub fn list(&self) -> io::Result<Vec<(NoteId, String)>> {
        let mut notes = Vec::new();
        for id in Self::ids() {
            match self.load(id) {
                Ok(text) => notes.push((id, text)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        Ok(notes)
    }

    pub fn load(&self, id: NoteId) -> io::Result<String> {
        fs::read_to_string(self.path(id)).map(|text| normalize(&text))
    }

    /// Returns None when all five slots are in use.
    pub fn create(&self, text: &str) -> io::Result<Option<NoteId>> {
        for id in Self::ids() {
            if !self.path(id).try_exists()? {
                self.save(id, text)?;
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    pub fn save(&self, id: NoteId, text: &str) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let temp = self.dir.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let written = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        let result = written.and_then(|()| fs::rename(&temp, self.path(id)));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    /// Drop a note using its current text, which may be newer than the file.
    pub fn drop_if_empty(&self, id: NoteId, text: &str) -> io::Result<bool> {
        if !text.trim().is_empty() {
            return Ok(false);
        }
        match self.delete(id) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(err) => Err(err),
        }
    }

    pub fn delete(&self, id: NoteId) -> io::Result<()> {
        fs::remove_file(self.path(id))
    }
}

#[derive(Debug)]
pub enum SaveOutcome {
    Saved,
    Superseded,
    Error(io::Error),
}

enum Job {
    Save {
        id: NoteId,
        rev: u64,
        text: String,
        reply: async_channel::Sender<SaveOutcome>,
    },
    DropEmpty {
        id: NoteId,
        reply: async_channel::Sender<io::Result<()>>,
    },
    Sync(Box<dyn FnOnce(&Store) + Send>),
}

/// Serialises note disk writes onto one background thread so autosaves and tab
/// switches stay off the UI thread while preserving write order and durability.
pub struct OrderedStore {
    store: Store,
    latest_rev: Arc<[AtomicU64; LIMIT]>,
    persisted_rev: Arc<[AtomicU64; LIMIT]>,
    tx: Option<mpsc::Sender<Job>>,
}

impl OrderedStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            store: Store::new(data_dir),
            latest_rev: Arc::new(std::array::from_fn(|_| AtomicU64::new(0))),
            persisted_rev: Arc::new(std::array::from_fn(|_| AtomicU64::new(0))),
            tx: None,
        }
    }

    fn bump_rev(&self, id: NoteId) -> u64 {
        self.latest_rev[id.slot()].fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn is_persisted(&self, id: NoteId, rev: u64) -> bool {
        self.persisted_rev[id.slot()].load(Ordering::Acquire) >= rev
    }

    fn worker(&mut self) -> Option<&mpsc::Sender<Job>> {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<Job>();
            let store = self.store.clone();
            let latest_rev = Arc::clone(&self.latest_rev);
            let persisted_rev = Arc::clone(&self.persisted_rev);
            match std::thread::Builder::new()
                .name("look-notes-writer".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        match job {
                            Job::Save {
                                id,
                                rev,
                                text,
                                reply,
                            } => {
                                let outcome = if latest_rev[id.slot()].load(Ordering::Acquire) > rev
                                {
                                    SaveOutcome::Superseded
                                } else {
                                    match store.save(id, &text) {
                                        Ok(()) => {
                                            persisted_rev[id.slot()].store(rev, Ordering::Release);
                                            SaveOutcome::Saved
                                        }
                                        Err(err) => SaveOutcome::Error(err),
                                    }
                                };
                                let _ = reply.send_blocking(outcome);
                            }
                            Job::DropEmpty { id, reply } => {
                                let result = match store.delete(id) {
                                    Ok(()) => Ok(()),
                                    Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
                                    Err(err) => Err(err),
                                };
                                let _ = reply.send_blocking(result);
                            }
                            Job::Sync(work) => work(&store),
                        }
                    }
                }) {
                Ok(_) => self.tx = Some(tx),
                Err(err) => {
                    eprintln!("Notes: writer thread failed to start: {err}");
                }
            }
        }
        self.tx.as_ref()
    }

    fn sync<T: Send + 'static>(&mut self, work: impl FnOnce(&Store) -> T + Send + 'static) -> T {
        let Some(tx) = self.tx.as_ref() else {
            return work(&self.store);
        };
        let (res_tx, res_rx) = mpsc::sync_channel(1);
        let job = Job::Sync(Box::new(move |store| {
            let _ = res_tx.send(work(store));
        }));
        match tx.send(job) {
            Ok(()) => res_rx.recv().expect("notes writer thread panicked"),
            Err(mpsc::SendError(Job::Sync(work))) => {
                self.tx = None;
                work(&self.store);
                res_rx.recv().expect("sync fallback produced result")
            }
            Err(_) => unreachable!(),
        }
    }

    /// Queue a background save for `id`, superseding any older queued save for
    /// that slot.
    pub fn save_async(
        &mut self,
        id: NoteId,
        text: String,
    ) -> (u64, async_channel::Receiver<SaveOutcome>) {
        let rev = self.bump_rev(id);
        let (reply_tx, reply_rx) = async_channel::bounded(1);
        let job = Job::Save {
            id,
            rev,
            text,
            reply: reply_tx,
        };
        let failed = match self.worker() {
            Some(tx) => match tx.send(job) {
                Ok(()) => return (rev, reply_rx),
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        self.tx = None;
        if let Job::Save {
            id,
            rev,
            text,
            reply,
        } = failed
        {
            let outcome = match self.store.save(id, &text) {
                Ok(()) => {
                    self.persisted_rev[id.slot()].store(rev, Ordering::Release);
                    SaveOutcome::Saved
                }
                Err(err) => SaveOutcome::Error(err),
            };
            let _ = reply.send_blocking(outcome);
        }
        (rev, reply_rx)
    }

    /// Queue removal of an empty note slot, superseding any older queued save
    /// for that slot.
    pub fn drop_empty_async(&mut self, id: NoteId) -> async_channel::Receiver<io::Result<()>> {
        self.bump_rev(id);
        let (reply_tx, reply_rx) = async_channel::bounded(1);
        let job = Job::DropEmpty {
            id,
            reply: reply_tx,
        };
        let failed = match self.worker() {
            Some(tx) => match tx.send(job) {
                Ok(()) => return reply_rx,
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        self.tx = None;
        if let Job::DropEmpty { id, reply } = failed {
            let result = match self.store.delete(id) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err),
            };
            let _ = reply.send_blocking(result);
        }
        reply_rx
    }

    /// Wait for every previously queued background operation to finish.
    pub fn flush(&mut self) {
        self.sync(|_| ());
    }

    pub fn list(&mut self) -> io::Result<Vec<(NoteId, String)>> {
        self.sync(|store| store.list())
    }

    pub fn create(&mut self, text: &str) -> io::Result<Option<NoteId>> {
        let text = text.to_owned();
        self.sync(move |store| store.create(&text))
    }

    pub fn save_sync(&mut self, id: NoteId, text: &str) -> io::Result<()> {
        let rev = self.bump_rev(id);
        let text = text.to_owned();
        let persisted_rev = Arc::clone(&self.persisted_rev);
        self.sync(move |store| {
            let result = store.save(id, &text);
            if result.is_ok() {
                persisted_rev[id.slot()].store(rev, Ordering::Release);
            }
            result
        })
    }

    pub fn drop_if_empty_sync(&mut self, id: NoteId, text: &str) -> io::Result<bool> {
        if text.trim().is_empty() {
            self.bump_rev(id);
        }
        let text = text.to_owned();
        self.sync(move |store| store.drop_if_empty(id, &text))
    }

    pub fn delete_sync(&mut self, id: NoteId) -> io::Result<()> {
        self.bump_rev(id);
        self.sync(move |store| store.delete(id))
    }
}

pub fn title(text: &str) -> &str {
    text.lines()
        .next()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .unwrap_or("Untitled")
}

pub fn normalize(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("talaria-notes-{}", uuid::Uuid::new_v4())))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn notes_are_plain_text_and_save_replaces_the_file() {
        let dir = TempDir::new();
        let store = Store::new(&dir.0);
        let id = store.create("heading\ntext").unwrap().unwrap();
        assert_eq!(
            fs::read_to_string(dir.0.join("notes/1.txt")).unwrap(),
            "heading\ntext"
        );
        store.save(id, "shorter").unwrap();
        assert_eq!(store.load(id).unwrap(), "shorter");
        assert_eq!(fs::read_dir(dir.0.join("notes")).unwrap().count(), 1);
    }

    #[test]
    fn five_slots_and_a_deleted_slot_can_be_reused() {
        let dir = TempDir::new();
        let store = Store::new(&dir.0);
        assert!(store.list().unwrap().is_empty());
        let first = store.create("first").unwrap().unwrap();
        for _ in 1..LIMIT {
            assert!(store.create("").unwrap().is_some());
        }
        assert_eq!(store.create("sixth").unwrap(), None);
        assert_eq!(store.list().unwrap().len(), LIMIT);
        assert_eq!(store.load(first).unwrap(), "first");
        store.delete(first).unwrap();
        assert_eq!(store.list().unwrap().len(), LIMIT - 1);
        assert_eq!(store.create("replacement").unwrap(), Some(first));
    }

    #[test]
    fn leaving_an_empty_note_removes_it_before_autosave() {
        let dir = TempDir::new();
        let store = Store::new(&dir.0);
        let id = store.create("cleared in the editor").unwrap().unwrap();
        assert!(store.drop_if_empty(id, "").unwrap());
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn leaving_a_note_with_text_keeps_it() {
        let dir = TempDir::new();
        let store = Store::new(&dir.0);
        let text = " \nSecond line\n ";
        let id = store.create(text).unwrap().unwrap();
        assert!(!store.drop_if_empty(id, text).unwrap());
        assert_eq!(store.list().unwrap(), vec![(id, text.to_owned())]);
    }

    #[test]
    fn leaving_a_whitespace_only_note_frees_its_slot() {
        let dir = TempDir::new();
        let store = Store::new(&dir.0);
        let text = " \t\n\u{2003}";
        let id = store.create(text).unwrap().unwrap();
        assert!(store.drop_if_empty(id, text).unwrap());
        assert_eq!(store.create("new note").unwrap(), Some(id));
    }

    #[test]
    fn titles_use_only_the_first_line_and_trim_it() {
        assert_eq!(title("  Café  \r\nsecond line"), "Café");
        assert_eq!(title(" \nsecond line"), "Untitled");
        assert_eq!(title(""), "Untitled");
        assert_eq!(normalize("one\r\ntwo\rthree"), "one\ntwo\nthree");
    }

    #[test]
    fn ordered_store_keeps_newest_save_and_flushes_durably() {
        let dir = TempDir::new();
        let mut store = OrderedStore::new(&dir.0);
        let id = store.create("initial").unwrap().unwrap();

        let (rev1, rx1) = store.save_async(id, "first".into());
        let (rev2, rx2) = store.save_async(id, "second".into());
        let (rev3, rx3) = store.save_async(id, "final".into());
        store.flush();

        assert!(matches!(
            rx1.recv_blocking().unwrap(),
            SaveOutcome::Saved | SaveOutcome::Superseded
        ));
        assert!(matches!(
            rx2.recv_blocking().unwrap(),
            SaveOutcome::Saved | SaveOutcome::Superseded
        ));
        assert!(matches!(rx3.recv_blocking().unwrap(), SaveOutcome::Saved));
        assert!(rev1 < rev2 && rev2 < rev3);
        assert!(store.is_persisted(id, rev3));
        assert_eq!(store.list().unwrap(), vec![(id, "final".to_owned())]);
    }

    #[test]
    fn ordered_store_delete_is_never_resurrected_by_prior_async_saves() {
        let dir = TempDir::new();
        let mut store = OrderedStore::new(&dir.0);
        let id = store.create("draft").unwrap().unwrap();

        let (_rev1, rx1) = store.save_async(id, "edit 1".into());
        let (_rev2, rx2) = store.save_async(id, "edit 2".into());
        store.delete_sync(id).unwrap();

        assert!(rx1.recv_blocking().is_ok());
        assert!(rx2.recv_blocking().is_ok());
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn ordered_store_drop_empty_async_frees_slot_before_subsequent_create() {
        let dir = TempDir::new();
        let mut store = OrderedStore::new(&dir.0);
        let id = store.create("temporary").unwrap().unwrap();

        let (_rev, _save_rx) = store.save_async(id, "updated".into());
        let drop_rx = store.drop_empty_async(id);
        let created = store.create("replacement").unwrap();

        assert!(drop_rx.recv_blocking().unwrap().is_ok());
        assert_eq!(created, Some(id));
        assert_eq!(store.list().unwrap(), vec![(id, "replacement".to_owned())]);
    }
}
