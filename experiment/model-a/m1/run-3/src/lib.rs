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
    let mut results: Vec<&'a FileEntry> = files
        .iter()
        .filter(|file| {
            query
                .name
                .as_ref()
                .map_or(true, |name| file.name.contains(name.as_str()))
                && query
                    .extension
                    .as_ref()
                    .map_or(true, |extension| file.extension.as_ref() == Some(extension))
                && query.min_size.map_or(true, |min_size| file.size >= min_size)
                && query.max_size.map_or(true, |max_size| file.size <= max_size)
        })
        .collect();

    results.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    results
}
