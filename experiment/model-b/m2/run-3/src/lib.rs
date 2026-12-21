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
    // 先按 (大小, 路径) 排序，再一次扫描把相同大小的连续记录切成组。
    let mut sorted: Vec<&FileEntry> = files.iter().collect();
    sorted.sort_by(|a, b| a.size.cmp(&b.size).then(a.relative_path.cmp(&b.relative_path)));

    let mut groups = Vec::new();
    let mut start = 0;
    while start < sorted.len() {
        let size = sorted[start].size;
        let mut end = start + 1;
        while end < sorted.len() && sorted[end].size == size {
            end += 1;
        }
        if end - start >= 2 {
            groups.push(SizeGroup {
                size,
                files: sorted[start..end].to_vec(),
            });
        }
        start = end;
    }
    groups
}
