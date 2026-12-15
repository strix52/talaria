use serde::Serialize;

#[derive(Serialize)]
pub struct FileMeta {
    pub size: Option<u64>,
    pub modified: Option<String>,
    pub is_image: bool,
    /// A block's row says nothing about what it points at (`format = "json"`
    /// carries a path and no kind), so the panel asks the filesystem which
    /// preview to draw.
    pub is_dir: bool,
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "tiff", "tif", "webp", "svg", "ico", "heic",
];
pub fn get_file_meta(path: &str) -> FileMeta {
    let p = std::path::Path::new(path);
    let meta = std::fs::metadata(p).ok();

    // A directory's own length is its entry table (4 KB on ext4, 0 on NTFS),
    // not its contents; folders show item counts instead.
    let size = meta.as_ref().filter(|m| !m.is_dir()).map(|m| m.len());

    let modified = meta.as_ref().and_then(|m| {
        let local = chrono::DateTime::<chrono::Local>::from(m.modified().ok()?);
        Some(local.format(MODIFIED_FORMAT).to_string())
    });

    let is_image = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false);

    FileMeta {
        size,
        modified,
        is_image,
        is_dir: meta.as_ref().map(|m| m.is_dir()).unwrap_or(false),
    }
}
pub fn get_app_version(path: &str) -> Option<String> {
    crate::platform::windows::version::read(path)
}
pub fn is_dev_build() -> bool {
    cfg!(debug_assertions)
}

pub fn copy_files_to_clipboard(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }

    crate::platform::windows::clipboard::copy_files(paths)
}
pub fn get_home_dir() -> Option<String> {
    // Prefer USERPROFILE so quick folders resolve for the current user.
    {
        std::env::var("USERPROFILE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| std::env::var("HOME").ok())
    }
}

#[derive(Serialize)]
pub struct QuickFolder {
    pub title: String,
    pub path: String,
}

/// Resolve the user's "quick" home folders for the search-time pin list.
/// On Windows, uses `SHGetKnownFolderPath` because Desktop/Documents/etc.
/// are routinely redirected (OneDrive, Group Policy) and the `~\Desktop`
/// guess is unreliable. Missing folders are omitted.
pub fn get_quick_folders() -> Vec<QuickFolder> {
    let mut folders: Vec<QuickFolder> = crate::platform::windows::known_folders::list()
        .into_iter()
        .map(|(title, path)| QuickFolder { title, path })
        .collect();
    // The Recycle Bin is a shell namespace, not a real directory, so it's
    // pinned with a `shell:` location that `open_path` hands to Explorer -
    // Ctrl+D empties it.
    folders.push(QuickFolder {
        title: "Recycle Bin".to_string(),
        path: "shell:RecycleBinFolder".to_string(),
    });
    folders
}

pub fn list_fonts() -> Vec<String> {
    crate::platform::windows::fonts::list()
}
/// List the contents of a directory for folder preview.
/// Returns items (folders first, then files, alphabetically), capped at 30.
pub const LIST_FOLDER_CAP: usize = 30;

#[derive(Serialize)]
pub struct FolderEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
}

#[derive(Serialize)]
pub struct FolderListing {
    pub items: Vec<FolderEntry>,
    pub file_count: usize,
    pub folder_count: usize,
    pub truncated: bool,
}
pub fn list_folder(path: &str) -> Option<FolderListing> {
    let entries = std::fs::read_dir(path).ok()?;

    let mut folders: Vec<String> = Vec::new();
    let mut files: Vec<String> = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            folders.push(name);
        } else {
            files.push(name);
        }
    }

    folders.sort_by_key(|a| a.to_ascii_lowercase());
    files.sort_by_key(|a| a.to_ascii_lowercase());

    let folder_count = folders.len();
    let file_count = files.len();
    let total = folder_count + file_count;

    let mut items: Vec<FolderEntry> = Vec::with_capacity(total.min(LIST_FOLDER_CAP));
    for name in &folders {
        if items.len() >= LIST_FOLDER_CAP {
            break;
        }
        items.push(FolderEntry {
            name: name.clone(),
            is_dir: true,
            size: None,
        });
    }
    for name in &files {
        if items.len() >= LIST_FOLDER_CAP {
            break;
        }
        let file_size = std::fs::metadata(std::path::Path::new(path).join(name))
            .ok()
            .map(|m| m.len());
        items.push(FolderEntry {
            name: name.clone(),
            is_dir: false,
            size: file_size,
        });
    }

    Some(FolderListing {
        truncated: total > LIST_FOLDER_CAP,
        items,
        file_count,
        folder_count,
    })
}

/// The preview's "Modified", in the user's own time zone.
const MODIFIED_FORMAT: &str = "%Y-%m-%d %H:%M";
