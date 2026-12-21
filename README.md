# 文件检索与重复文件分析工具

本科选修课课程设计，命令行程序。实现全部基础功能，并选择 **UTF-8 内容搜索** 作为唯一扩展，没有加入并行扫描和目录监听。

## 1. 功能对照

| 要求 | 实现 |
|---|---|
| 目录扫描 | 递归普通文件，记录相对路径、名称、扩展名、字节大小、修改时间；包含隐藏文件；跳过符号链接 |
| 组合检索 | 名称子串、扩展名、最小/最大大小按 AND 组合；名称和扩展名区分大小写；大小边界包含；按相对路径升序 |
| 重复分析 | 大小候选分组 → 流式 SHA-256 → 相同摘要逐字节核验；输出重复组和理论节省空间 |
| 索引保存与更新 | JSON 保存/加载；每次以完整扫描结果重建索引；报告新增、修改、删除，旧路径不会残留 |
| 运行报告 | 成功、跳过、失败数及错误路径；单文件读取失败不会中断其他文件 |
| 扩展：内容搜索 | 按行搜索 UTF-8 文本，输出路径、行号、匹配行；二进制和非 UTF-8 文件明确跳过 |

## 2. 构建与运行

在本目录执行（Git Bash）：

```bash
source ../../env.sh
cargo build
cargo test
```

也可以使用完整路径激活 `D:\workBuudy_workSapce\rust\env.sh`。实际使用版本为 Rust 1.100.0，依赖版本已锁定在 `Cargo.lock`。

### 扫描并保存索引

```bash
cargo run -- scan testdata --index ../../rust_target/demo-index.json
```

不传 `--index` 时默认使用当前目录的 `file-index.json`。再次执行同一命令会比较新旧索引并打印新增、修改、删除路径。

### 组合查询

```bash
cargo run -- search --index ../../rust_target/demo-index.json \
  --name a --extension txt --min-size 1 --max-size 100
```

四个条件均可省略；扩展名写 `txt`，不要写 `.txt`。修改时间以 Unix 纪元毫秒数保存和显示。

### 重复文件分析

```bash
cargo run -- duplicates --index ../../rust_target/demo-index.json
```

`testdata/docs/a.txt` 与 `b.txt` 内容相同；`c.txt` 大小相同但内容不同，因此只有前两个文件进入重复组，理论节省 25 字节。

### 内容搜索（扩展）

```bash
cargo run -- content needle --index ../../rust_target/demo-index.json
```

搜索区分大小写。输出示例：`docs/a.txt:2:needle in a`。`binary.dat` 会被明确跳过。

### 查看命令帮助

```bash
cargo run -- --help
cargo run -- search --help
```

## 3. 正确性说明

- **链接安全**：`DirEntry::file_type` 不跟随符号链接，链接文件和链接目录都跳过，避免循环和越出根目录。
- **重复判断**：大小相同只叫候选；SHA-256 相同仍不直接确认。逐字节核验使用 `BufReader::fill_buf`，不会把“两次读取长度不同”误判为内容不同。
- **节省空间**：组内文件大小均为 `s`，数量为 `n`，保留一份可节省 `s × (n - 1)`；总计使用 `u128` 降低求和溢出风险。
- **索引更新**：新旧索引按相对路径放入 `BTreeMap` 比较。新增和删除看路径集合，修改看大小和修改时间；新索引来自完整扫描而非追加。
- **错误隔离**：目录读取、摘要、逐字节核验、内容读取的错误都记录到报告；能够继续处理的文件不会被放弃。
- **M1/M2**：分别位于 `src/query.rs` 和 `src/duplicates.rs`，公开固定函数 `search`、`size_candidates`，返回引用且不改变输入。

## 4. 测试

```bash
cargo test
```

当前共 **13 项测试通过**：11 项单元测试 + 2 项命令行集成测试。覆盖组合条件与边界、大小写、结果排序、输入不变、候选分组、同摘要桶逐字节核验、节省空间、索引增删改、JSON 重载、内容搜索，以及扫描后文件读取失败时其他重复组继续处理。

## 5. 目录结构

```text
src/
  main.rs        命令行参数与文本报告
  lib.rs         模块入口
  model.rs       文件记录和报告结构
  scanner.rs     递归扫描
  query.rs       M1 组合查询
  duplicates.rs  M2 大小候选、摘要和逐字节核验
  index.rs       JSON 索引及新旧比较
  content.rs     UTF-8 内容搜索扩展
tests/cli.rs     端到端测试
testdata/        可复现演示数据
experiment/      对照实验原始代码、固定测试和记录
```

## 6. 有意的简化

- 内容搜索为便于先验证完整 UTF-8，会将单个文件读入内存；摘要和逐字节核验仍是流式读取。
- “修改”依据大小和修改时间，不为更新索引额外计算全目录摘要；若内容改变但二者都未变，需要重新扫描前确保元数据更新。
- 非 UTF-8 路径以 lossy 字符串展示；本课程演示数据使用 UTF-8 路径。

## 7. 对照实验状态

模型 A 的完整项目两轮记录、M1/M2 各三次独立首次输出及固定测试均已保存在 `experiment/`。第二个不同模型尚未接入，`experiment/model-b/` 只提供待填位置；在补齐真实输出前，不能声称已经完成“两模型对照”。
