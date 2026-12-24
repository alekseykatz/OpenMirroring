//! Where the program keeps its data. Never beside the exe or the source code.
use std::path::PathBuf;

/// The settings, the log, the pair and the developer image: %LOCALAPPDATA%\OpenMirroring.
pub fn place() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("OpenMirroring")
}

/// The same folder, which is made when it is missing.
pub fn data_dir() -> PathBuf {
    let path = place();
    let _ = std::fs::create_dir_all(&path);
    path
}

pub fn phone_dir() -> PathBuf {
    let path = data_dir().join("phone");
    let _ = std::fs::create_dir_all(&path);
    path
}

pub fn pair_files() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(phone_dir()) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("remote_") && name.ends_with(".plist")
        })
        .collect();
    files.sort();
    files
}

/// Deletes every saved pair and the code of its phone. True when nothing is left.
pub fn forget_pair() -> bool {
    for file in pair_files() {
        let _ = std::fs::remove_file(file.with_extension("address"));
        let _ = std::fs::remove_file(file.with_extension("code"));
        let _ = std::fs::remove_file(file);
    }
    pair_files().is_empty()
}
