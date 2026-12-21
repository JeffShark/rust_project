use crate::model::{FileEntry, UpdateReport};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

pub const INDEX_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct Index {
    pub version: u32,
    pub root: PathBuf,
    pub files: Vec<FileEntry>,
}

impl Index {
    pub fn new(root: PathBuf, mut files: Vec<FileEntry>) -> Self {
        files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        Self {
            version: INDEX_VERSION,
            root,
            files,
        }
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let reader = BufReader::new(File::open(path)?);
        let index: Self = serde_json::from_reader(reader).map_err(io::Error::other)?;
        if index.version != INDEX_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("不支持的索引版本: {}", index.version),
            ));
        }
        Ok(index)
    }

    pub fn load_if_exists(path: &Path) -> io::Result<Option<Self>> {
        match Self::load(path) {
            Ok(index) => Ok(Some(index)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut writer = BufWriter::new(File::create(path)?);
        serde_json::to_writer_pretty(&mut writer, self).map_err(io::Error::other)?;
        writer.write_all(b"\n")?;
        writer.flush()
    }
}

/// 用本次完整扫描结果重建索引，同时与旧索引按相对路径比较。
/// 修改判断基于大小和修改时间；缺失路径进入 deleted，不会留下失效条目。
pub fn compare(old: Option<&Index>, new: &Index) -> UpdateReport {
    let mut report = UpdateReport::default();
    let Some(old) = old else {
        report.added = new
            .files
            .iter()
            .map(|file| file.relative_path.clone())
            .collect();
        return report;
    };

    let old_files: BTreeMap<_, _> = old
        .files
        .iter()
        .map(|file| (file.relative_path.as_str(), file))
        .collect();
    let new_files: BTreeMap<_, _> = new
        .files
        .iter()
        .map(|file| (file.relative_path.as_str(), file))
        .collect();

    for (path, file) in &new_files {
        match old_files.get(path) {
            None => report.added.push((*path).to_owned()),
            Some(old_file) if old_file != file => report.modified.push((*path).to_owned()),
            Some(_) => {}
        }
    }
    for path in old_files.keys() {
        if !new_files.contains_key(path) {
            report.deleted.push((*path).to_owned());
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, size: u64, modified_ms: u64) -> FileEntry {
        FileEntry {
            relative_path: path.into(),
            name: path.into(),
            extension: None,
            size,
            modified_ms,
        }
    }

    #[test]
    fn detects_added_modified_and_deleted() {
        let old = Index::new(
            "root".into(),
            vec![
                entry("same", 1, 1),
                entry("changed", 1, 1),
                entry("gone", 1, 1),
            ],
        );
        let new = Index::new(
            "root".into(),
            vec![
                entry("same", 1, 1),
                entry("changed", 2, 1),
                entry("new", 1, 1),
            ],
        );

        let report = compare(Some(&old), &new);
        assert_eq!(report.added, ["new"]);
        assert_eq!(report.modified, ["changed"]);
        assert_eq!(report.deleted, ["gone"]);
    }

    #[test]
    fn saves_and_loads_json_index() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("index.json");
        let index = Index::new("root".into(), vec![entry("a.txt", 3, 10)]);
        index.save(&path).unwrap();

        let loaded = Index::load(&path).unwrap();
        assert_eq!(loaded.root, PathBuf::from("root"));
        assert_eq!(loaded.files, index.files);
    }
}
