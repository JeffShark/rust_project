#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub relative_path: String,
    pub name: String,
    pub extension: Option<String>,
    pub size: u64,
    pub modified_ms: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Query {
    pub name: Option<String>,
    pub extension: Option<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
}

pub fn search<'a>(files: &'a [FileEntry], query: &Query) -> Vec<&'a FileEntry> {
    let mut result = Vec::new();
    for file in files {
        if let Some(name) = query.name.as_deref() {
            if !file.name.contains(name) {
                continue;
            }
        }
        if let Some(extension) = query.extension.as_deref() {
            if file.extension.as_deref() != Some(extension) {
                continue;
            }
        }
        if let Some(min_size) = query.min_size {
            if file.size < min_size {
                continue;
            }
        }
        if let Some(max_size) = query.max_size {
            if file.size > max_size {
                continue;
            }
        }
        result.push(file);
    }
    result.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    result
}
