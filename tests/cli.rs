use file_tool::index::Index;
use file_tool::model::{AnalysisState, RecordState};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run(arguments: &[&str], current_dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_file-tool"))
        .args(arguments)
        .current_dir(current_dir)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn complete_cli_workflow_and_index_update() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"same\nneedle a\n").unwrap();
    fs::write(root.join("b.txt"), b"same\nneedle a\n").unwrap();
    fs::write(root.join("c.txt"), b"diff\nneedle c\n").unwrap();
    fs::write(root.join(".hidden"), b"hidden").unwrap();
    fs::write(root.join("binary.dat"), b"needle\0").unwrap();

    // 不传 --index，验证默认路径；索引位于扫描根目录之外。
    let output = run(&["scan", root.to_str().unwrap()], temp.path());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout(&output).contains("成功 5，跳过 0，失败 0"));

    let output = run(
        &[
            "search",
            "--name",
            "a.",
            "--extension",
            "txt",
            "--min-size",
            "14",
            "--max-size",
            "14",
        ],
        temp.path(),
    );
    assert!(output.status.success());
    assert!(stdout(&output).contains("a.txt"));
    assert!(stdout(&output).contains("共匹配 1 个文件"));

    let output = run(&["duplicates"], temp.path());
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("重复组 1"));
    assert!(text.contains("a.txt"));
    assert!(text.contains("b.txt"));
    assert!(!text.contains("  c.txt\n"));
    assert!(text.contains("理论可节省 14 字节"));

    let output = run(&["content", "needle"], temp.path());
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("a.txt:2:needle a"));
    assert!(text.contains("c.txt:2:needle c"));
    assert!(text.contains("跳过（二进制文件）: binary.dat"));

    // 用大小变化表示修改，避免依赖不同文件系统的修改时间精度。
    fs::write(root.join("a.txt"), b"changed and longer\n").unwrap();
    fs::write(root.join("new.rs"), b"fn main() {}\n").unwrap();
    fs::remove_file(root.join("b.txt")).unwrap();
    let output = run(&["scan", root.to_str().unwrap()], temp.path());
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("新增 1，修改 1，删除 1"));
    assert!(text.contains("新增: new.rs"));
    assert!(text.contains("修改: a.txt"));
    assert!(text.contains("删除: b.txt"));

    let index = Index::load(&temp.path().join("file-index.json")).unwrap();
    assert_eq!(index.version, 2);
    assert!(
        !index
            .files
            .iter()
            .any(|record| record.entry.relative_path == "b.txt")
    );
    let new_record = index
        .files
        .iter()
        .find(|record| record.entry.relative_path == "new.rs")
        .unwrap();
    assert_eq!(new_record.state, RecordState::Confirmed);
    assert_eq!(new_record.analysis, AnalysisState::Complete);
    assert!(new_record.digest.is_some());
}

#[test]
fn duplicate_read_failure_does_not_stop_other_groups() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"aaaa").unwrap();
    fs::write(root.join("b.txt"), b"aaaa").unwrap();
    fs::write(root.join("c.txt"), b"cccc").unwrap();
    fs::write(root.join("d.txt"), b"cccc").unwrap();
    assert!(
        run(&["scan", root.to_str().unwrap()], temp.path())
            .status
            .success()
    );

    // b 已在索引中，但分析前被移走；c/d 仍须完成分析。
    fs::remove_file(root.join("b.txt")).unwrap();
    let output = run(&["duplicates"], temp.path());
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("b.txt"));
    let text = stdout(&output);
    assert!(text.contains("c.txt"));
    assert!(text.contains("d.txt"));
    assert!(text.contains("共 1 个重复组"));
}

#[test]
fn jobs_values_produce_consistent_results() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.bin"), vec![1_u8; 80_000]).unwrap();
    fs::write(root.join("b.bin"), vec![1_u8; 80_000]).unwrap();
    fs::write(root.join("c.bin"), vec![2_u8; 80_000]).unwrap();
    fs::write(root.join("d.bin"), vec![2_u8; 80_000]).unwrap();
    fs::write(root.join("e.txt"), b"unique").unwrap();

    for jobs in ["1", "2", "4"] {
        let index = format!("index-{jobs}.json");
        let output = run(
            &["scan", root.to_str().unwrap(), "--index", &index, "--jobs", jobs],
            temp.path(),
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout(&output).contains(&format!("工作线程 {jobs}")));
    }

    let baseline = Index::load(&temp.path().join("index-1.json")).unwrap();
    for jobs in ["2", "4"] {
        let other = Index::load(&temp.path().join(format!("index-{jobs}.json"))).unwrap();
        let left: Vec<_> = baseline
            .files
            .iter()
            .map(|record| (&record.entry, &record.digest, record.analysis))
            .collect();
        let right: Vec<_> = other
            .files
            .iter()
            .map(|record| (&record.entry, &record.digest, record.analysis))
            .collect();
        assert_eq!(left, right);
    }

    let mut outputs = Vec::new();
    for jobs in ["1", "2", "4"] {
        let output = run(
            &["duplicates", "--index", "index-1.json", "--jobs", jobs],
            temp.path(),
        );
        assert!(output.status.success());
        let text: Vec<String> = stdout(&output)
            .lines()
            .filter(|line| !line.starts_with("内容分析："))
            .map(str::to_owned)
            .collect();
        outputs.push(text.join("\n"));
    }
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[1], outputs[2]);
    assert!(outputs[0].contains("共 2 个重复组"));
}

#[test]
fn invalid_jobs_and_corrupt_index_fail_without_overwriting() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"hello").unwrap();

    let output = run(
        &["scan", root.to_str().unwrap(), "--jobs", "0"],
        temp.path(),
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("jobs 必须为正整数"));
    assert!(!temp.path().join("file-index.json").exists());

    // 损坏的索引必须明确报错，且不能被新扫描覆盖。
    let index_path = temp.path().join("file-index.json");
    fs::write(&index_path, b"{ broken json").unwrap();
    let output = run(&["scan", root.to_str().unwrap()], temp.path());
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("损坏"));
    assert_eq!(fs::read(&index_path).unwrap(), b"{ broken json");

    // 未知版本同样报错且不覆盖。
    fs::write(&index_path, br#"{"version":99,"root":"x","files":[]}"#).unwrap();
    let before = fs::read(&index_path).unwrap();
    let output = run(&["scan", root.to_str().unwrap()], temp.path());
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("99"));
    assert_eq!(fs::read(&index_path).unwrap(), before);
}

#[test]
fn root_failure_keeps_old_index_intact() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"hello").unwrap();
    let index_path = temp.path().join("file-index.json");
    assert!(
        run(
            &[
                "scan",
                root.to_str().unwrap(),
                "--index",
                index_path.to_str().unwrap()
            ],
            temp.path()
        )
        .status
        .success()
    );
    let saved = fs::read(&index_path).unwrap();

    fs::remove_dir_all(&root).unwrap();
    let output = run(
        &[
            "scan",
            root.to_str().unwrap(),
            "--index",
            index_path.to_str().unwrap(),
        ],
        temp.path(),
    );
    assert!(!output.status.success());
    assert_eq!(fs::read(&index_path).unwrap(), saved);
    assert!(Index::load(&index_path).is_ok());
}

#[test]
fn v0_index_is_loaded_and_upgraded_on_scan() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"hello").unwrap();
    let canonical_root = fs::canonicalize(&root).unwrap();
    let meta = fs::metadata(root.join("a.txt")).unwrap();
    let modified_ms = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;

    let index_path = temp.path().join("v0-index.json");
    let v0 = serde_json::json!({
        "version": 1,
        "root": canonical_root.to_string_lossy(),
        "files": [{
            "relative_path": "a.txt",
            "name": "a.txt",
            "extension": "txt",
            "size": meta.len(),
            "modified_ms": modified_ms
        }]
    });
    fs::write(&index_path, serde_json::to_vec_pretty(&v0).unwrap()).unwrap();

    let output = run(
        &[
            "scan",
            root.to_str().unwrap(),
            "--index",
            index_path.to_str().unwrap(),
        ],
        temp.path(),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let index = Index::load(&index_path).unwrap();
    assert_eq!(index.version, 2);
    let record = &index.files[0];
    assert_eq!(record.state, RecordState::Confirmed);
    assert_eq!(record.analysis, AnalysisState::Complete);
    assert!(record.digest.is_some());
}
