use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const MARKER: &str = ".look-imported";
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
        .write(true)
        .create(true)
        .truncate(false)
        .open(dest.join(MARKER))?;
    marker.lock()?;
    if marker.metadata()?.len() != 0 {
        return Ok(());
    }

    for source in sources {
        for item in SETTINGS {
            let from = source.join(item);
            log_copy(copy_missing(&from, &dest.join(item)), &from);
        }

        let from = source.join("look.db");
        log_copy(copy_database(&from, dest), &from);
    }
    if let Some(home_data) = sources.iter().find(|path| path.ends_with(".look")) {
        let from = home_data.with_file_name(".look.config");
        log_copy(copy_missing(&from, &dest.join("config")), &from);
    }

    marker.write_all(b"Look import attempted\n")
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
        fs::copy(source, dest)?;
    }
    Ok(())
}

fn copy_database(source: &Path, dest: &Path) -> io::Result<()> {
    let target = dest.join(crate::state::DB_FILE);
    if !source.is_file() || target.exists() {
        return Ok(());
    }

    // SQLite can have committed usage records in the WAL. Stage both files
    // without opening Look's database, then publish the main file last.
    let staging = dest.join(format!(".look-import-db-{}", std::process::id()));
    fs::create_dir(&staging)?;
    let wal = source.with_file_name("look.db-wal");
    let result = (|| {
        let before = fingerprint(source, &wal)?;
        fs::copy(source, staging.join("db"))?;
        if before.1.is_some() {
            fs::copy(&wal, staging.join("wal"))?;
        }
        if before != fingerprint(source, &wal)? {
            return Err(io::Error::other(
                "Look changed its database during the copy",
            ));
        }
        let target_wal = dest.join(format!("{}-wal", crate::state::DB_FILE));
        if target_wal.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Talaria WAL already exists",
            ));
        }
        if before.1.is_some() {
            fs::rename(staging.join("wal"), &target_wal)?;
        }
        let published = fs::rename(staging.join("db"), target);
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
}
