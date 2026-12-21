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
    let mut groups: BTreeMap<u64, Vec<&FileEntry>> = BTreeMap::new();

    for file in files {
        groups.entry(file.size).or_default().push(file);
    }

    groups
        .into_iter()
        .filter_map(|(size, mut files)| {
            if files.len() < 2 {
                return None;
            }

            files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
            Some(SizeGroup { size, files })
        })
        .collect()
}
