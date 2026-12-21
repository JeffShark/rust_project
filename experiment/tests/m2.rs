use experiment_m2::{FileEntry, size_candidates};

fn entry(path: &str, size: u64) -> FileEntry {
    FileEntry {
        relative_path: path.into(),
        name: path.into(),
        extension: None,
        size,
        modified_ms: 0,
    }
}

#[test]
fn filters_sorts_and_does_not_modify_input() {
    let files = vec![
        entry("z", 5),
        entry("b", 1),
        entry("a", 5),
        entry("d", 1),
        entry("c", 1),
        entry("single", 9),
    ];
    let original = files.clone();
    let groups = size_candidates(&files);
    let summary: Vec<Vec<&str>> = groups
        .iter()
        .map(|group| {
            assert!(group.files.len() >= 2);
            group.files.iter().map(|file| file.relative_path.as_str()).collect()
        })
        .collect();
    let sizes: Vec<u64> = groups.iter().map(|group| group.size).collect();
    assert_eq!(sizes, [1, 5]);
    assert_eq!(summary, [vec!["b", "c", "d"], vec!["a", "z"]]);
    assert_eq!(files, original);
}

#[test]
fn empty_and_all_singletons_have_no_candidates() {
    assert!(size_candidates(&[]).is_empty());
    let files = vec![entry("a", 1), entry("b", 2)];
    assert!(size_candidates(&files).is_empty());
}
