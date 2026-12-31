use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{Entry, Target, short_path, touched_at};

/// All PDFs below the given directories, the newest first.
pub fn scan(dirs: &[PathBuf], home: &Path) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut todo: Vec<PathBuf> = dirs.to_vec();
    while let Some(dir) = todo.pop() {
        let Ok(items) = fs::read_dir(&dir) else {
            continue;
        };
        for item in items.flatten() {
            let name = item.file_name();
            let Ok(kind) = item.file_type() else { continue };
            if name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = item.path();
            if kind.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                && (kind.is_file() || path.is_file())
            {
                found.push(convert(path, home));
            }
        }
    }
    found.sort_by_cached_key(|e| (-e.at, e.title.to_lowercase(), e.key.clone()));
    found.dedup_by(|a, b| a.key == b.key);
    found
}

fn convert(path: PathBuf, home: &Path) -> Entry {
    let mut parent = path.parent().unwrap_or(Path::new(""));
    // Zotero keeps each file in a folder with a random name, as in
    // `Zotero/storage/D4P22Z7F`.
    if let Some(storage) = parent.parent().filter(|p| p.ends_with("Zotero/storage")) {
        parent = storage.parent().unwrap_or(storage);
    }
    Entry {
        key: format!("pdf:{}", path.display()),
        title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        detail: short_path(parent, home),
        at: touched_at(&path),
        open: false,
        keywords: String::new(),
        target: Target::Pdf(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_pdfs_recursively_and_skips_the_rest() {
        let home = std::env::temp_dir().join(format!("isle-pdfs-{}", std::process::id()));
        let docs = home.join("Documents");
        for dir in ["uni/year 1", ".trash"] {
            fs::create_dir_all(docs.join(dir)).unwrap();
        }
        for file in ["b.pdf", "uni/year 1/Алгебра.PDF", "notes.txt", ".trash/old.pdf", ".x.pdf"]
        {
            fs::write(docs.join(file), "").unwrap();
        }
        let paper = home.join("Zotero/storage/D4P22Z7F");
        fs::create_dir_all(&paper).unwrap();
        fs::write(paper.join("Lin - 2024.pdf"), "").unwrap();
        let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        fs::File::open(paper.join("Lin - 2024.pdf")).unwrap().set_modified(soon).unwrap();
        // Listing a directory twice must not list its files twice.
        let found = scan(&[docs.clone(), home.clone(), home.join("missing")], &home);
        fs::remove_dir_all(&home).unwrap();

        let seen: Vec<_> = found.iter().map(|e| (e.title.as_str(), e.detail.as_str())).collect();
        assert_eq!(seen[0], ("Lin - 2024", "~/Zotero"), "the newest comes first");
        assert_eq!(seen.len(), 3);
        assert!(seen.contains(&("b", "~/Documents")));
        assert!(seen.contains(&("Алгебра", "~/Documents/uni/year 1")));
    }
}
