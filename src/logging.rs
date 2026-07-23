//! 统一日志：tracing 生态 + 大小滚动 + 启动清理。
//!
//! - 写到 `%APPDATA%/firepush/logs/<时间戳>.log`，目录不存在自动创建。
//! - 文件名形如 `2026-07-23-03.29.123.log`；每次启动新建主文件。
//! - 单文件写满 1 MiB 自动滚动到新的时间戳文件继续记录。
//! - 启动检查 `logs/` 下文件数：超过 10 个只保留最近 10 个，其余删除。
//! - 通过 `tracing-log` 桥接，现有全部 `log::info!/warn!/error!` 调用零改动自动路由到此。
//! - 行内时间戳可读（`2026-07-23 15:31:53.123 LEVEL 消息`）。
//! - 写盘走非阻塞 worker（满则丢日志也绝不在实时推流/编码线程上阻塞）。

use chrono::Local;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::Layer;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::filter::LevelFilter;

/// 日志子目录（相对 `%APPDATA%`）。
const LOG_SUBDIR: &str = "firepush/logs";
/// 单文件大小上限（字节）。满则滚动到新时间戳文件。
const ROLL_LIMIT: u64 = 1_048_576; // 1 MiB
/// 启动保留的最近日志文件数。
const KEEP_FILES: usize = 10;

/// 行内可读本地时间戳：`2026-07-23 15:31:53.123`
struct LocalTimer;

impl FormatTime for LocalTimer {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        write!(w, "{}", Local::now().format("%Y-%m-%d %H:%M:%S%.3f"))
    }
}

/// 按字节计数、满 `ROLL_LIMIT` 自动滚动到新时间戳文件的 writer。
///
/// 被 `tracing-appender` 的非阻塞 worker 线程独占持有，因此 `written` 计数无并发问题。
struct SizeRollingWriter {
    dir: PathBuf,
    file: File,
    written: u64,
}

impl SizeRollingWriter {
    fn new(dir: &Path) -> io::Result<Self> {
        let path = unique_timestamp_path(dir);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            file,
            written: 0,
        })
    }

    /// 关闭当前文件，以新时间戳名新建并继续写入。
    fn roll(&mut self) -> io::Result<()> {
        let path = unique_timestamp_path(&self.dir);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        self.file = file;
        self.written = 0;
        Ok(())
    }
}

impl io::Write for SizeRollingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // 写前预判：若本次写入会超过上限则先滚动，保证单文件不超过 ~1MiB。
        if self.written + buf.len() as u64 > ROLL_LIMIT {
            self.roll()?;
        }
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// 生成形如 `2026-07-23-03.29.123.log` 的时间戳文件名；同名已存在则追加序号避免冲突。
fn unique_timestamp_path(dir: &Path) -> PathBuf {
    let base = Local::now().format("%Y-%m-%d-%H.%M%.3f").to_string();
    let mut path = dir.join(format!("{}.log", base));
    if path.exists() {
        let mut i = 1;
        loop {
            path = dir.join(format!("{}-{}.log", base, i));
            if !path.exists() {
                break;
            }
            i += 1;
        }
    }
    path
}

/// 启动清理：按修改时间降序，超过 `KEEP_FILES` 个时只保留最近 `KEEP_FILES` 个，其余删除。
///
/// 在新建主文件之前调用，确保刚创建的主文件始终是「最近的」，绝不会被自己删掉。
fn cleanup_logs(dir: &Path) {
    let mut files: Vec<(SystemTime, PathBuf)> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().map_or(false, |x| x == "log"))
            .filter_map(|e| {
                e.metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .map(|t| (t, e.path()))
            })
            .collect(),
        Err(_) => return,
    };
    files.sort_by(|a, b| b.0.cmp(&a.0)); // 最新在前
    for (idx, (_, p)) in files.iter().enumerate() {
        if idx >= KEEP_FILES {
            let _ = fs::remove_file(p);
        }
    }
}

/// 初始化全局日志。幂等：重复调用安全（第二次忽略）。
///
/// 在 `main()` 开头调用；测试模块也应在起点调用，使 `log::` 输出有后端。
pub fn init_logging() {
    // 1) 目录（%APPDATA%/firepush/logs），不存在则建。
    let dir = match dirs::config_dir() {
        Some(d) => d.join(LOG_SUBDIR),
        None => return,
    };
    let _ = fs::create_dir_all(&dir);

    // 2) 启动清理（>10 留最近 10）。先于新建主文件，保证新主文件不被误删。
    cleanup_logs(&dir);

    // 3) 滚动 writer + 非阻塞（丢日志也不阻塞实时推流/编码线程）。
    let rolling = match SizeRollingWriter::new(&dir) {
        Ok(r) => r,
        Err(_) => return,
    };
    let (non_blocking, guard) = tracing_appender::non_blocking(rolling);
    // 保活 worker 线程，避免 drop 后日志停写。
    std::mem::forget(guard);

    // 4) 文件层：可读时间戳 + 无 ANSI + INFO 级别。
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(non_blocking)
        .with_timer(LocalTimer)
        .with_target(false)
        .with_ansi(false)
        .with_level(true)
        .with_filter(LevelFilter::INFO);

    // 5) 注册。测试构建额外挂一个 stdout 层，便于 `cargo test --nocapture` 查看。
    let registry = tracing_subscriber::registry().with(file_layer);
    #[cfg(test)]
    let registry = registry.with(
        tracing_subscriber::fmt::layer()
            .with_writer(io::stdout)
            .with_timer(LocalTimer)
            .with_target(false)
            .with_ansi(false)
            .with_level(true)
            .with_filter(LevelFilter::INFO),
    );

    let _ = registry.try_init();

    // 6) 桥接 `log::` 宏 → tracing，使全项目既有 log 调用无需改动即生效。
    let _ = tracing_log::LogTracer::init();
    // 避免 log DEBUG/TRACE 进入 tracing 造成无谓开销（实际过滤仍由上面 INFO 层决定）。
    log::set_max_level(log::LevelFilter::Info);
}
