use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{Entry, Target};

/// All PDFs below the given directories, sorted by name.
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
    found.sort_by_cached_key(|e| (e.title.to_lowercase(), e.detail.clone()));
    found.dedup_by(|a, b| a.key == b.key);
    found
}

fn convert(path: PathBuf, home: &Path) -> Entry {
    let parent = path.parent().unwrap_or(Path::new(""));
    let detail = match parent.strip_prefix(home) {
        Ok(rest) => Path::new("~").join(rest),
        Err(_) => parent.to_owned(),
    };
    Entry {
        key: format!("pdf:{}", path.display()),
        title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        detail: detail.display().to_string(),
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
        // Listing a directory twice must not list its files twice.
        let found = scan(&[docs.clone(), docs.clone(), home.join("missing")], &home);
        fs::remove_dir_all(&home).unwrap();

        let seen: Vec<_> = found.iter().map(|e| (e.title.as_str(), e.detail.as_str())).collect();
        assert_eq!(seen, [("b", "~/Documents"), ("Алгебра", "~/Documents/uni/year 1")]);
    }
}
