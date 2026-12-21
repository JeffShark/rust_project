use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub relative_path: String,
    pub name: String,
    pub extension: Option<String>,
    pub size: u64,
    pub modified_ms: u64,
}

#[derive(Debug)]
pub struct SizeGroup<'a> {
    pub size: u64,
    pub files: Vec<&'a FileEntry>,
}

pub fn size_candidates(files: &[FileEntry]) -> Vec<SizeGroup<'_>> {
    let mut buckets: HashMap<u64, Vec<&FileEntry>> = HashMap::new();
    for file in files {
        buckets.entry(file.size).or_default().push(file);
    }

    let mut groups: Vec<SizeGroup<'_>> = buckets
        .into_iter()
        .filter_map(|(size, mut group)| {
            if group.len() < 2 {
                return None;
            }
            group.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            Some(SizeGroup { size, files: group })
        })
        .collect();
    groups.sort_by(|a, b| a.size.cmp(&b.size));
    groups
}
