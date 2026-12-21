use std::collections::BTreeMap;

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
    let mut buckets: BTreeMap<u64, Vec<&FileEntry>> = BTreeMap::new();
    for file in files {
        buckets.entry(file.size).or_insert_with(Vec::new).push(file);
    }

    let mut groups = Vec::new();
    for (size, mut group) in buckets {
        if group.len() >= 2 {
            group.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            groups.push(SizeGroup { size, files: group });
        }
    }
    groups
}
