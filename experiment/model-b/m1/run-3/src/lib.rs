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
    let name_filter = query.name.as_ref().map(|name| name.to_lowercase());
    let extension_filter = query.extension.as_ref().map(|extension| extension.to_lowercase());

    let mut result: Vec<&FileEntry> = files
        .iter()
        .filter(|entry| {
            name_filter
                .as_ref()
                .map_or(true, |name| entry.name.to_lowercase().contains(name))
                && extension_filter.as_ref().map_or(true, |extension| {
                    entry
                        .extension
                        .as_ref()
                        .map_or(false, |value| value.to_lowercase() == *extension)
                })
                && query.min_size.map_or(true, |min| entry.size >= min)
                && query.max_size.map_or(true, |max| entry.size <= max)
        })
        .collect();

    result.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    result
}
