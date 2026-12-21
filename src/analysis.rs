use crate::index::IndexRecord;
use crate::model::{AnalysisState, ErrorRecord};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, mpsc};
use std::thread;
use std::time::UNIX_EPOCH;

/// 流式读取固定缓冲区大小（64 KiB），不会把整个文件读入内存。
pub const HASH_BUFFER_SIZE: usize = 64 * 1024;
/// 待处理队列的设计上限（有界队列容量）。
pub const QUEUE_CAPACITY: usize = 16;

/// 一次内容分析的运行指标。
#[derive(Debug, Clone, Default)]
pub struct AnalysisMetrics {
    /// 工作线程数：jobs=1 时为主线程顺序执行，jobs>=2 时为 jobs 个工作线程。
    pub workers: usize,
    /// 待处理队列设计容量。
    pub queue_capacity: usize,
    /// 运行期间队列长度的实际峰值。
    pub queue_peak: usize,
    /// 运行期间同时打开文件数的实际峰值。
    pub open_files_peak: usize,
}

#[derive(Debug, Clone)]
struct HashOutcome {
    digest: Option<String>,
    analysis: AnalysisState,
    error: Option<String>,
}

/// 统计同时打开文件数：打开成功时加一并更新峰值，文件句柄释放时减一。
pub(crate) struct OpenTracker<'a> {
    current: &'a AtomicUsize,
    peak: &'a AtomicUsize,
}

impl<'a> OpenTracker<'a> {
    pub(crate) fn new(current: &'a AtomicUsize, peak: &'a AtomicUsize) -> Self {
        Self { current, peak }
    }

    pub(crate) fn open(&self, path: &Path) -> io::Result<TrackedFile<'a>> {
        let file = File::open(path)?;
        let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        Ok(TrackedFile {
            file,
            current: self.current,
        })
    }
}

/// 带计数器的文件包装，Drop 时减少“当前打开文件数”。
pub(crate) struct TrackedFile<'a> {
    file: File,
    current: &'a AtomicUsize,
}

impl Drop for TrackedFile<'_> {
    fn drop(&mut self) {
        self.current.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Read for TrackedFile<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.file.read(buffer)
    }
}

/// 有界任务队列：固定容量，生产者在队列满时等待，消费者在队列空时等待。
struct TaskQueue {
    items: VecDeque<usize>,
    capacity: usize,
    closed: bool,
}

fn push_task(
    queue: &Mutex<TaskQueue>,
    not_empty: &Condvar,
    not_full: &Condvar,
    index: usize,
    queue_peak: &AtomicUsize,
) {
    let mut guard = queue.lock().unwrap();
    while guard.items.len() >= guard.capacity {
        guard = not_full.wait(guard).unwrap();
    }
    guard.items.push_back(index);
    let length = guard.items.len();
    queue_peak.fetch_max(length, Ordering::SeqCst);
    drop(guard);
    not_empty.notify_one();
}

fn pop_task(queue: &Mutex<TaskQueue>, not_empty: &Condvar, not_full: &Condvar) -> Option<usize> {
    let mut guard = queue.lock().unwrap();
    loop {
        if let Some(index) = guard.items.pop_front() {
            drop(guard);
            not_full.notify_one();
            return Some(index);
        }
        if guard.closed {
            return None;
        }
        guard = not_empty.wait(guard).unwrap();
    }
}

fn close_queue(queue: &Mutex<TaskQueue>, not_empty: &Condvar) {
    let mut guard = queue.lock().unwrap();
    guard.closed = true;
    drop(guard);
    not_empty.notify_all();
}

fn metadata_signature(metadata: &fs::Metadata) -> io::Result<(u64, u64)> {
    let modified_ms = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX);
    Ok((metadata.len(), modified_ms))
}

/// 读取一次文件并计算 SHA-256。
/// 读取前后各取一次元数据 `(大小, 修改时间)`：
/// - 返回 `Ok(Some(digest))`：前后一致，摘要有效；
/// - 返回 `Ok(None)`：读取期间元数据发生变化，需要重试；
/// - 返回 `Err`：打开或读取失败。
fn hash_attempt(
    root: &Path,
    entry: &crate::model::FileEntry,
    tracker: &OpenTracker<'_>,
) -> io::Result<Option<String>> {
    let path = root.join(&entry.relative_path);
    let before = metadata_signature(&fs::metadata(&path)?)?;
    let mut file = tracker.open(&path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; HASH_BUFFER_SIZE];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    drop(file);
    let after = metadata_signature(&fs::metadata(&path)?)?;
    if before != after {
        return Ok(None);
    }
    Ok(Some(format!("{:x}", hasher.finalize())))
}

/// 元数据变化时最多重试一次；再次变化则标记未完成分析。
fn hash_with_retry(
    root: &Path,
    entry: &crate::model::FileEntry,
    tracker: &OpenTracker<'_>,
) -> HashOutcome {
    hash_with_retry_impl(|| hash_attempt(root, entry, tracker))
}

fn hash_with_retry_impl<F>(mut attempt: F) -> HashOutcome
where
    F: FnMut() -> io::Result<Option<String>>,
{
    let mut last_error = String::new();
    for attempt_number in 0..2 {
        match attempt() {
            Ok(Some(digest)) => {
                return HashOutcome {
                    digest: Some(digest),
                    analysis: AnalysisState::Complete,
                    error: None,
                };
            }
            Ok(None) => {
                last_error = if attempt_number == 0 {
                    "文件在内容分析前后发生变化，正在重试".to_owned()
                } else {
                    "文件在内容分析前后再次发生变化，重试一次后仍未稳定".to_owned()
                };
            }
            Err(error) => {
                last_error = format!("读取失败: {error}");
                break;
            }
        }
    }
    HashOutcome {
        digest: None,
        analysis: AnalysisState::Incomplete,
        error: Some(format!("内容分析未完成: {last_error}")),
    }
}

/// 对 `targets` 指定的记录计算内容摘要，结果写回记录的 `digest / analysis / error`。
///
/// - `jobs = 1` 时在主线程顺序执行，不创建线程，作为顺序对照；
/// - `jobs >= 2` 时启动 `jobs` 个工作线程，经固定容量队列领取任务，
///   工作线程只返回计算结果，由主线程统一合并，不直接修改索引。
/// - 任务只携带记录下标，工作线程借用索引中的相对路径，不克隆整份索引或文件内容。
pub fn hash_records(
    root: &Path,
    records: &mut [IndexRecord],
    targets: &[usize],
    jobs: usize,
) -> (AnalysisMetrics, Vec<ErrorRecord>) {
    let jobs = jobs.max(1);
    let mut metrics = AnalysisMetrics {
        workers: jobs,
        queue_capacity: QUEUE_CAPACITY,
        queue_peak: 0,
        open_files_peak: 0,
    };
    if targets.is_empty() {
        return (metrics, Vec::new());
    }

    let current_open = AtomicUsize::new(0);
    let peak_open = AtomicUsize::new(0);
    let tracker = OpenTracker::new(&current_open, &peak_open);
    let mut outcomes: Vec<(usize, HashOutcome)> = Vec::with_capacity(targets.len());

    if jobs == 1 {
        // 顺序对照：待处理队列不启用，实际队列峰值为 0。
        for &index in targets {
            let outcome = hash_with_retry(root, &records[index].entry, &tracker);
            outcomes.push((index, outcome));
        }
    } else {
        let queue = Mutex::new(TaskQueue {
            items: VecDeque::with_capacity(QUEUE_CAPACITY),
            capacity: QUEUE_CAPACITY,
            closed: false,
        });
        let not_empty = Condvar::new();
        let not_full = Condvar::new();
        let queue_peak = AtomicUsize::new(0);
        let (result_tx, result_rx) = mpsc::channel::<(usize, HashOutcome)>();
        let entries: &[IndexRecord] = records;

        let queue_ref = &queue;
        let not_empty_ref = &not_empty;
        let not_full_ref = &not_full;
        let tracker_ref = &tracker;

        thread::scope(|scope| {
            for _ in 0..jobs {
                let sender = result_tx.clone();
                scope.spawn(move || {
                    loop {
                        let Some(index) = pop_task(queue_ref, not_empty_ref, not_full_ref) else {
                            break;
                        };
                        let outcome =
                            hash_with_retry(root, &entries[index].entry, tracker_ref);
                        // 汇总端在主线程；工作线程只发送结果。
                        let _ = sender.send((index, outcome));
                    }
                });
            }

            // 主线程作为生产者投递任务；队列满时会阻塞等待，不会无限堆积。
            for &index in targets {
                push_task(&queue, &not_empty, &not_full, index, &queue_peak);
            }
            close_queue(&queue, &not_empty);
        });
        drop(result_tx);

        outcomes.extend(result_rx.into_iter());
        metrics.queue_peak = queue_peak.load(Ordering::SeqCst);
    }

    metrics.open_files_peak = peak_open.load(Ordering::SeqCst);

    let mut errors = Vec::new();
    for (index, outcome) in outcomes {
        let record = &mut records[index];
        record.digest = outcome.digest;
        record.analysis = outcome.analysis;
        record.error = outcome.error.clone();
        if let Some(message) = outcome.error {
            // 读取失败时旧摘要不得保留，上方已把 digest 置为 None。
            errors.push(ErrorRecord {
                path: record.entry.relative_path.clone(),
                message,
            });
        }
    }
    errors.sort_by(|a, b| a.path.cmp(&b.path));
    (metrics, errors)
}

/// 逐字节核验两个文件是否完全相等（使用可变长缓冲区，避免两次读取长度不同时误判）。
pub(crate) fn files_equal(
    root: &Path,
    left_path: &str,
    right_path: &str,
    tracker: &OpenTracker<'_>,
) -> io::Result<bool> {
    let mut left = BufReader::with_capacity(HASH_BUFFER_SIZE, tracker.open(&root.join(left_path))?);
    let mut right =
        BufReader::with_capacity(HASH_BUFFER_SIZE, tracker.open(&root.join(right_path))?);

    loop {
        let left_buffer = left.fill_buf()?;
        let right_buffer = right.fill_buf()?;
        if left_buffer.is_empty() || right_buffer.is_empty() {
            return Ok(left_buffer.is_empty() && right_buffer.is_empty());
        }
        let count = left_buffer.len().min(right_buffer.len());
        if left_buffer[..count] != right_buffer[..count] {
            return Ok(false);
        }
        left.consume(count);
        right.consume(count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FileEntry;
    use std::fs;

    fn record(path: &str, size: u64, modified_ms: u64) -> IndexRecord {
        IndexRecord::confirmed(FileEntry {
            relative_path: path.into(),
            name: path.into(),
            extension: None,
            size,
            modified_ms,
        })
    }

    #[test]
    fn sequential_and_concurrent_jobs_produce_same_digests() {
        let temp = tempfile::tempdir().unwrap();
        for (name, content) in [
            ("a.bin", vec![1_u8; 200_000]),
            ("b.bin", vec![2_u8; 200_000]),
            ("c.bin", vec![1_u8; 200_000]),
            ("d.bin", b"small".to_vec()),
        ] {
            fs::write(temp.path().join(name), content).unwrap();
        }
        let mut base = Vec::new();
        for name in ["a.bin", "b.bin", "c.bin", "d.bin"] {
            let meta = fs::metadata(temp.path().join(name)).unwrap();
            let modified_ms = metadata_signature(&meta).unwrap().1;
            base.push(record(name, meta.len(), modified_ms));
        }
        let targets: Vec<usize> = (0..base.len()).collect();
        let mut sequential = base.clone();
        let (metrics1, errors1) = hash_records(temp.path(), &mut sequential, &targets, 1);
        assert!(errors1.is_empty());
        assert_eq!(metrics1.workers, 1);
        assert_eq!(metrics1.queue_peak, 0);
        assert_eq!(metrics1.open_files_peak, 1);

        for jobs in [2, 4] {
            let mut concurrent = base.clone();
            let (metrics, errors) = hash_records(temp.path(), &mut concurrent, &targets, jobs);
            assert!(errors.is_empty());
            assert_eq!(metrics.workers, jobs);
            assert_eq!(metrics.queue_capacity, QUEUE_CAPACITY);
            assert!(metrics.queue_peak <= QUEUE_CAPACITY);
            assert!(metrics.open_files_peak <= jobs);
            for (left, right) in sequential.iter().zip(concurrent.iter()) {
                assert_eq!(left.digest, right.digest);
                assert_eq!(left.analysis, AnalysisState::Complete);
            }
        }
        assert_eq!(sequential[0].digest, sequential[2].digest);
        assert_ne!(sequential[0].digest, sequential[1].digest);
    }

    #[test]
    fn metadata_change_retries_at_most_once_then_marks_incomplete() {
        // 两次都发现变化：只尝试两次（首次 + 重试一次），标记未完成分析。
        let mut calls = 0;
        let outcome = hash_with_retry_impl(|| {
            calls += 1;
            Ok(None)
        });
        assert_eq!(calls, 2);
        assert_eq!(outcome.analysis, AnalysisState::Incomplete);
        assert!(outcome.digest.is_none());
        assert!(outcome.error.unwrap().contains("重试一次后仍未稳定"));

        // 首次发现变化、重试后稳定：可以完成分析。
        let mut sequence = [Ok(None), Ok(Some("digest-ok".to_owned()))].into_iter();
        let outcome = hash_with_retry_impl(|| sequence.next().unwrap());
        assert_eq!(outcome.analysis, AnalysisState::Complete);
        assert_eq!(outcome.digest.as_deref(), Some("digest-ok"));

        // 读取错误不重试，直接记录错误路径。
        let mut read_calls = 0;
        let outcome = hash_with_retry_impl(|| {
            read_calls += 1;
            Err(io::Error::other("拒绝访问"))
        });
        assert_eq!(read_calls, 1);
        assert_eq!(outcome.analysis, AnalysisState::Incomplete);
        assert!(outcome.error.unwrap().contains("拒绝访问"));
    }

    #[test]
    fn read_failure_clears_old_digest_and_keeps_other_results() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a.bin"), b"same").unwrap();
        fs::write(temp.path().join("c.bin"), b"same").unwrap();
        let meta = fs::metadata(temp.path().join("a.bin")).unwrap();
        let sig = metadata_signature(&meta).unwrap();
        let mut records = vec![
            record("a.bin", sig.0, sig.1),
            record("missing.bin", 4, 0),
            record("c.bin", sig.0, sig.1),
        ];
        records[1].digest = Some("old-digest".into());
        records[1].analysis = AnalysisState::Complete;

        let (metrics, errors) = hash_records(temp.path(), &mut records, &[0, 1, 2], 2);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].path, "missing.bin");
        assert_eq!(records[1].digest, None);
        assert_eq!(records[1].analysis, AnalysisState::Incomplete);
        assert_eq!(records[0].analysis, AnalysisState::Complete);
        assert_eq!(records[2].analysis, AnalysisState::Complete);
        assert!(metrics.open_files_peak <= 2);
    }
}
