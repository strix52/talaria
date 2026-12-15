use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const LIMIT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NoteId(u8);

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
}
