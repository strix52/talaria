use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const MARKER: &str = ".look-imported";
const COMPLETE: &str = "Look import complete\n";
const SETTINGS: &[&str] = &["config", "sources", "connectors", "bin"];

pub(super) fn migrate() -> io::Result<()> {
    let Some(home) = look_engine::config_path::home().map(PathBuf::from) else {
        return Ok(());
    };
    let dest = super::data_dir();
    let home_data = home.join(".look");
    let legacy_db_dir = dest.with_file_name("Look");

    import(&[&legacy_db_dir, &home_data], &dest)
}

fn import(sources: &[&Path], dest: &Path) -> io::Result<()> {
    if !sources.iter().any(|source| source.is_dir()) {
        return Ok(());
    }

    fs::create_dir_all(dest)?;
    let mut marker = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dest.join(MARKER))?;
    marker.lock()?;
    let mut status = String::new();
    marker.read_to_string(&mut status)?;
    if status == COMPLETE {
        return Ok(());
    }

    for source in sources {
        for item in SETTINGS {
            let from = source.join(item);
            log_copy(copy_missing(&from, &dest.join(item)), &from);
        }

        let from = source.join("look.db");
        copy_database(&from, dest).map_err(|err| {
            io::Error::new(
                err.kind(),
                format!("Could not import {}: {err}", from.display()),
            )
        })?;
    }
    if let Some(home_data) = sources.iter().find(|path| path.ends_with(".look")) {
        let from = home_data.with_file_name(".look.config");
        log_copy(copy_missing(&from, &dest.join("config")), &from);
    }

    marker.set_len(0)?;
    std::io::Seek::rewind(&mut marker)?;
    marker.write_all(COMPLETE.as_bytes())?;
    marker.sync_all()
}

fn log_copy(result: io::Result<()>, source: &Path) {
    if let Err(err) = result {
        eprintln!("Look import: could not copy {}: {err}", source.display());
    }
}

fn copy_missing(source: &Path, dest: &Path) -> io::Result<()> {
    let entry = match fs::symlink_metadata(source) {
        Ok(entry) => entry,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let existing = match fs::symlink_metadata(dest) {
        Ok(entry) => Some(entry),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    if entry.is_dir() {
        match existing {
            Some(entry) if entry.is_dir() => {}
            Some(_) => return Ok(()),
            None => fs::create_dir(dest)?,
        }
        for child in fs::read_dir(source)? {
            let child = child?;
            log_copy(
                copy_missing(&child.path(), &dest.join(child.file_name())),
                &child.path(),
            );
        }
    } else if (entry.is_file() || (entry.is_symlink() && source.is_file())) && existing.is_none() {
        copy_file_atomic(source, dest)?;
    }
    Ok(())
}

/// Copies `source` into `dest` via a sibling temp file and rename so a crash
/// mid-copy never leaves a truncated file behind that blocks a retry.
fn copy_file_atomic(source: &Path, dest: &Path) -> io::Result<()> {
    let mut temp_name = dest.file_name().unwrap_or_default().to_os_string();
    temp_name.push(".look-import.tmp");
    let temp = dest.with_file_name(temp_name);
    let _ = fs::remove_file(&temp);
    let copied = copy_and_sync(source, &temp).and_then(|()| fs::rename(&temp, dest));
    if copied.is_err() {
        let _ = fs::remove_file(&temp);
    }
    copied
}

fn copy_and_sync(source: &Path, dest: &Path) -> io::Result<()> {
    let mut input = File::open(source)?;
    let mut output = File::create(dest)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()
}

fn copy_database(source: &Path, dest: &Path) -> io::Result<()> {
    let target = dest.join(crate::state::DB_FILE);
    if target.exists() {
        return Ok(());
    }
    match fs::metadata(source) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    }

    // SQLite can have committed usage records in the WAL. Stage both files
    // without opening Look's database, then publish the main file last.
    // The caller holds the exclusive marker lock, so a single staging directory
    // is safe and any leftover from a crashed attempt is cleared before retry.
    let staging = dest.join(".look-import-db");
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir(&staging)?;
    let wal = source.with_file_name("look.db-wal");
    let result = (|| {
        let before = fingerprint(source, &wal)?;
        let staged_db = staging.join("db");
        let staged_wal = staging.join("wal");
        copy_and_sync(source, &staged_db)?;
        if before.1.is_some() {
            copy_and_sync(&wal, &staged_wal)?;
        }
        if before != fingerprint(source, &wal)? {
            return Err(io::Error::other(
                "Look changed its database during the copy",
            ));
        }
        // `target` does not exist, so any leftover WAL/SHM is an orphan from a
        // crashed previous import attempt and must be cleared before publishing.
        let target_wal = dest.join(format!("{}-wal", crate::state::DB_FILE));
        let target_shm = dest.join(format!("{}-shm", crate::state::DB_FILE));
        remove_if_exists(&target_wal)?;
        remove_if_exists(&target_shm)?;
        if before.1.is_some() {
            fs::rename(&staged_wal, &target_wal)?;
        }
        let published = fs::rename(&staged_db, &target);
        if published.is_err() && before.1.is_some() {
            log_copy(fs::remove_file(&target_wal), &target_wal);
        }
        published
    })();
    if let Err(err) = fs::remove_dir_all(&staging) {
        eprintln!("Look import: could not remove {}: {err}", staging.display());
    }
    result
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

type FileVersion = (u64, std::time::SystemTime);

fn fingerprint(db: &Path, wal: &Path) -> io::Result<(FileVersion, Option<FileVersion>)> {
    fn version(path: &Path) -> io::Result<FileVersion> {
        let metadata = File::open(path)?.metadata()?;
        Ok((metadata.len(), metadata.modified()?))
    }
    let wal_version = match version(wal) {
        Ok(version) => Some(version),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    Ok((version(db)?, wal_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "talaria-import-{label}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn copies_settings_sources_and_usage_without_touching_look() {
        let temp = Temp::new("copy");
        let old = temp.0.join("look");
        let new = temp.0.join("talaria");
        fs::create_dir_all(old.join("sources")).unwrap();
        for (name, contents) in [
            ("config", "layout=split\nsuper_actions_enabled=true"),
            ("super-actions.toml", "legacy layout"),
            ("sources/example.toml", "[example]"),
            ("look.db", "usage"),
            ("look.db-wal", "recent usage"),
        ] {
            fs::write(old.join(name), contents).unwrap();
        }

        import(&[&old], &new).unwrap();

        for (from, to) in [
            ("config", "config"),
            ("sources/example.toml", "sources/example.toml"),
            ("look.db", "talaria.db"),
            ("look.db-wal", "talaria.db-wal"),
        ] {
            assert_eq!(
                fs::read(old.join(from)).unwrap(),
                fs::read(new.join(to)).unwrap()
            );
        }
        assert!(old.join("super-actions.toml").is_file());
        assert!(!new.join("super-actions.toml").exists());
        assert!(new.join(MARKER).is_file());
    }

    #[test]
    fn keeps_existing_settings_and_does_not_import_again() {
        let temp = Temp::new("repeat");
        let old = temp.0.join("look");
        let new = temp.0.join("talaria");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("config"), "look").unwrap();
        fs::write(new.join("config"), "talaria").unwrap();

        import(&[&old], &new).unwrap();
        fs::write(old.join("look.db"), "added later").unwrap();
        import(&[&old], &new).unwrap();

        assert_eq!(fs::read_to_string(new.join("config")).unwrap(), "talaria");
        assert!(!new.join("talaria.db").exists());
    }

    #[test]
    fn missing_look_directory_is_a_no_op() {
        let temp = Temp::new("missing");
        let new = temp.0.join("talaria");
        import(&[&temp.0.join("missing")], &new).unwrap();
        assert!(!new.exists());
    }

    #[test]
    fn retry_cleans_up_crashed_staging_and_orphan_wal_and_completes() {
        let temp = Temp::new("retry-orphan");
        let old = temp.0.join("look");
        let new = temp.0.join("talaria");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(new.join(".look-import-db")).unwrap();
        fs::write(old.join("look.db"), "fresh-db").unwrap();
        // Simulate a crashed earlier run: incomplete marker, leftover staging
        // directory, and orphaned WAL/SHM with no talaria.db yet.
        fs::write(new.join(MARKER), "").unwrap();
        fs::write(new.join(".look-import-db").join("db"), "partial").unwrap();
        fs::write(new.join("talaria.db-wal"), "stale-wal").unwrap();
        fs::write(new.join("talaria.db-shm"), "stale-shm").unwrap();

        import(&[&old], &new).unwrap();

        assert_eq!(
            fs::read_to_string(new.join("talaria.db")).unwrap(),
            "fresh-db"
        );
        assert!(!new.join("talaria.db-wal").exists());
        assert!(!new.join("talaria.db-shm").exists());
        assert!(!new.join(".look-import-db").exists());
        assert_eq!(fs::read_to_string(new.join(MARKER)).unwrap(), COMPLETE);
    }

    #[test]
    fn existing_talaria_db_and_wal_are_not_overwritten_on_retry() {
        let temp = Temp::new("keep-db");
        let old = temp.0.join("look");
        let new = temp.0.join("talaria");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("look.db"), "old-db").unwrap();
        fs::write(new.join("talaria.db"), "existing-db").unwrap();
        fs::write(new.join("talaria.db-wal"), "existing-wal").unwrap();

        import(&[&old], &new).unwrap();

        assert_eq!(
            fs::read_to_string(new.join("talaria.db")).unwrap(),
            "existing-db"
        );
        assert_eq!(
            fs::read_to_string(new.join("talaria.db-wal")).unwrap(),
            "existing-wal"
        );
        assert_eq!(fs::read_to_string(new.join(MARKER)).unwrap(), COMPLETE);
    }
}
