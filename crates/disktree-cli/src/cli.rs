//! Command-line argument parsing and human duration parsing for
//! `disktree-cli`.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use clap::{
    Arg, ArgAction, CommandFactory as _, FromArgMatches as _, Parser,
    Subcommand, ValueEnum,
};
use disktree_core::locale::{simplified_chinese, tr};
use disktree_core::tr_format;
use disktree_scanner::{CachePolicy, Metric, ScanOptions, StorageMode};

#[derive(Clone, Debug, Parser)]
#[command(name = "disktree-cli", version, about = tr(
    "Fast disk usage explorer with a 15-minute Protobuf cache, SWR, and JSON.",
    "快速查看磁盘占用，支持 15 分钟 Protobuf 缓存、后台刷新和 JSON 输出。",
))]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    #[arg(help = tr("Directory to inspect (defaults to current working directory).", "扫描目录（默认为当前工作目录）。"))]
    pub path: Option<PathBuf>,

    #[arg(long, default_value = "15m", value_parser = parse_duration, help = tr(
        "Maximum cache age before revalidation. Examples: 0, 30s, 15m, 1h, 2h30m.",
        "缓存重新验证前的最长有效期。示例：0、30s、15m、1h、2h30m。",
    ))]
    pub max_age: Duration,

    #[arg(long, alias = "no-cache", help = tr(
        "Ignore cached freshness and force a live scan (still updates cache).",
        "强制实时扫描，并更新缓存。",
    ))]
    pub fresh: bool,

    #[arg(long, help = tr(
        "Return stale cached data immediately without waiting for revalidation (in `--json` / non-TTY mode).",
        "立即返回过期缓存（适用于 --json 或非交互模式）。",
    ))]
    pub stale_ok: bool,

    #[arg(long = "revalidate", value_name = "PATH", help = tr(
        "Force revalidation of specific subtrees before/during the scan.",
        "在扫描前或扫描期间强制重新验证指定子目录。",
    ))]
    pub revalidate_paths: Vec<PathBuf>,

    #[arg(long, value_enum, default_value_t = ModeArg::Auto, help = tr(
        "Storage backend mode (auto falls back to in-memory on full/RO disks).",
        "缓存存储方式（自动模式下，磁盘已满或只读时改用内存）。",
    ))]
    pub mode: ModeArg,

    #[arg(long, value_name = "DIR", help = tr(
        "Override the cache DB directory (stores `scan-cache.redb` inside it).",
        "指定 scan-cache.redb 缓存数据库的存放目录。",
    ))]
    pub cache_dir: Option<PathBuf>,

    #[arg(long, help = tr("Output a single structured JSON document (`schema_version: 1`).", "输出一个结构化 JSON 文档（schema_version: 1）。"))]
    pub json: bool,

    #[arg(long, help = tr(
        "Output newline-delimited JSON (streaming records or SWR snapshots).",
        "逐行输出 JSON（流式记录或后台刷新期间的快照）。",
    ))]
    pub ndjson: bool,

    #[arg(long, help = tr(
        "Run in bounded-memory O(depth) streaming mode (implies `--ndjson`).",
        "以流式模式扫描，内存占用随目录深度增长（同时启用 --ndjson）。",
    ))]
    pub stream: bool,

    #[arg(long, help = tr(
        "With `--ndjson`, emit stale cached snapshot first then live snapshot.",
        "与 --ndjson 一起使用时，先输出过期快照，再输出实时快照。",
    ))]
    pub swr: bool,

    #[arg(long, help = tr(
        "Maximum depth emitted in JSON/text output (unlimited if omitted).",
        "JSON 或文本输出的最大目录深度（默认不限）。",
    ))]
    pub depth: Option<usize>,

    #[arg(long, help = tr(
        "Maximum number of children emitted per directory in JSON/text output.",
        "JSON 或文本输出中每个目录的最大子项数。",
    ))]
    pub top: Option<usize>,

    #[arg(short = 'a', long, help = tr(
        "Measure and rank by apparent file length instead of allocated blocks.",
        "按逻辑大小（文件长度）统计和排序。",
    ))]
    pub apparent_size: bool,

    #[arg(short = 'H', long, help = tr(
        "Exclude hidden dotfiles/dot-directories from totals and display.",
        "在统计和显示中排除以点开头的文件和目录。",
    ))]
    pub no_hidden: bool,

    #[arg(short = 'l', long, help = tr("Follow symbolic links while walking.", "扫描时跟随符号链接。"))]
    pub follow_links: bool,

    #[arg(short = 'X', long, help = tr("Cross filesystem mount boundaries while walking.", "扫描时允许跨越文件系统的挂载边界。"))]
    pub cross_filesystems: bool,

    #[arg(long, value_enum, default_value_t = MetricArg::Bytes, help = tr("Ranking metric for children.", "子项的排序指标。"))]
    pub metric: MetricArg,

    #[arg(long, help = tr("Fixed worker threads for scanning (defaults to CPU count).", "扫描线程数（默认为 CPU 数量）。"))]
    pub scan_threads: Option<usize>,

    #[arg(long, value_enum, default_value_t = BackendArg::Auto, help = tr(
        "Directory enumeration / metadata strategy (auto, statx, uring, portable).",
        "列出目录和读取元数据的方式（auto、statx、uring、portable）。",
    ))]
    pub backend: BackendArg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum BackendArg {
    Auto,
    Statx,
    Uring,
    Portable,
}

#[derive(Clone, Debug, Subcommand)]
pub enum Command {
    #[command(about = tr(
        "Mark one or more paths dirty in the cache DB (e.g. after deleting files) so subsequent runs revalidate them immediately.",
        "将指定路径的缓存标记为过期，以便下次扫描立即重新验证（例如在删除文件后）。",
    ))]
    Invalidate {
        #[arg(required = true, help = tr("Paths to invalidate (may already be deleted).", "使缓存失效的路径（也可以是已删除的路径）。"))]
        paths: Vec<PathBuf>,

        #[arg(long, help = tr("Emit JSON output.", "以 JSON 格式输出。"))]
        json: bool,
    },
    #[command(about = tr("Inspect or maintain the scan cache database.", "查看或维护扫描缓存数据库。"))]
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
}

#[derive(Clone, Debug, Subcommand)]
pub enum CacheAction {
    #[command(about = tr(
        "Print cache DB location, size, indexed directories, and chunk count.",
        "显示缓存数据库的位置、大小、已索引目录数和数据块数量。",
    ))]
    Status {
        #[arg(long, help = tr("Emit JSON output.", "以 JSON 格式输出。"))]
        json: bool,
    },
    #[command(about = tr("Delete all cached entries.", "删除所有缓存记录。"))]
    Clear {
        #[arg(long, help = tr("Emit JSON output.", "以 JSON 格式输出。"))]
        json: bool,
    },
    #[command(about = tr(
        "Remove cached chunks older than `--older-than` (default: 24h).",
        "删除超过 --older-than 指定时长的缓存块（默认 24h）。",
    ))]
    Prune {
        #[arg(long, default_value = "24h", value_parser = parse_duration, help = tr(
            "Age threshold for cached chunks.", "清理缓存块的时长阈值。",
        ))]
        older_than: Duration,
        #[arg(long, help = tr("Emit JSON output.", "以 JSON 格式输出。"))]
        json: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ModeArg {
    Auto,
    Memory,
    Stream,
    TempDb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum MetricArg {
    Bytes,
    Apparent,
    Files,
}

impl Cli {
    pub fn parse_args() -> Self {
        if !simplified_chinese() {
            return Self::parse();
        }
        let mut command = Self::command();
        // Build first so the generated help and version flags can be translated.
        command.build();
        let mut matches = chinese_help(command).get_matches();
        Self::from_arg_matches_mut(&mut matches)
            .unwrap_or_else(|err| err.exit())
    }

    pub fn storage_mode(&self) -> StorageMode {
        if self.stream || self.mode == ModeArg::Stream {
            return StorageMode::Streaming;
        }
        if let Some(dir) = &self.cache_dir {
            return StorageMode::Persistent {
                path: dir.join("scan-cache.redb"),
                strict: false,
            };
        }
        match self.mode {
            ModeArg::Auto => StorageMode::Auto,
            ModeArg::Memory => StorageMode::InMemory,
            ModeArg::Stream => StorageMode::Streaming,
            ModeArg::TempDb => StorageMode::TempDb,
        }
    }

    pub fn scan_options(&self) -> ScanOptions {
        ScanOptions {
            apparent_size: self.apparent_size
                || self.metric == MetricArg::Apparent,
            follow_links: self.follow_links,
            include_hidden: !self.no_hidden,
            one_filesystem: !self.cross_filesystems,
            max_depth: None,
            dedup_hardlinks: true,
            threads: self.scan_threads,
            backend: match self.backend {
                BackendArg::Auto => disktree_scanner::ScanBackend::Auto,
                BackendArg::Portable => disktree_scanner::ScanBackend::Portable,
                BackendArg::Statx => {
                    disktree_scanner::ScanBackend::parse("statx")
                        .unwrap_or(disktree_scanner::ScanBackend::Auto)
                }
                BackendArg::Uring => {
                    disktree_scanner::ScanBackend::parse("uring")
                        .unwrap_or(disktree_scanner::ScanBackend::Auto)
                }
            },
        }
    }

    pub const fn metric(&self) -> Metric {
        if self.apparent_size {
            return Metric::ApparentBytes;
        }
        match self.metric {
            MetricArg::Bytes => Metric::Bytes,
            MetricArg::Apparent => Metric::ApparentBytes,
            MetricArg::Files => Metric::Files,
        }
    }

    pub fn cache_policy(&self) -> CachePolicy {
        CachePolicy {
            ttl: self.max_age,
            stale_while_revalidate: true,
            force_refresh: self.fresh,
            reuse_fresh_subtrees: !self.fresh,
            ..CachePolicy::default()
        }
    }
}

fn chinese_help(command: clap::Command) -> clap::Command {
    let mut template = String::from("{about-with-newline}\n用法：{usage}\n");
    if command.has_subcommands() {
        template.push_str("\n子命令\n{subcommands}\n");
    }
    if command.get_positionals().next().is_some() {
        template.push_str("\n参数\n{positionals}\n");
    }
    if command.get_arguments().any(|arg| !arg.is_positional()) {
        template.push_str("\n选项\n{options}\n");
    }
    let command = if command.get_name() == "help" {
        command.about("显示此消息或指定子命令的帮助。")
    } else {
        command
    };
    command
        .help_template(template)
        .mut_args(chinese_arg_help)
        .mut_subcommands(chinese_help)
}

fn chinese_arg_help(arg: Arg) -> Arg {
    match arg.get_action() {
        ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong => {
            return arg.help("显示帮助");
        }
        ArgAction::Version => return arg.help("显示版本"),
        action if !action.takes_values() => return arg,
        _ => {}
    }
    let mut help = arg.get_help().map(ToString::to_string).unwrap_or_default();
    let defaults = arg.get_default_values();
    if !arg.is_hide_default_value_set() && !defaults.is_empty() {
        let values = defaults
            .iter()
            .map(|value| value.to_string_lossy())
            .collect::<Vec<_>>()
            .join("、");
        let _ = write!(help, " [默认：{values}]");
    }
    let possible = arg.get_possible_values();
    let possible = possible
        .iter()
        .filter(|value| !value.is_hide_set())
        .map(clap::builder::PossibleValue::get_name)
        .collect::<Vec<_>>();
    if !arg.is_hide_possible_values_set() && !possible.is_empty() {
        let _ = write!(help, " [可用值：{}]", possible.join("、"));
    }
    arg.hide_default_value(true)
        .hide_possible_values(true)
        .help(help)
}

/// Parse a compact human duration such as `0`, `45s`, `15m`, `1h`, `1h30m`,
/// or `2d`.
pub fn parse_duration(input: &str) -> Result<Duration, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(tr("duration cannot be empty", "时长不能为空").to_owned());
    }
    if trimmed == "0" {
        return Ok(Duration::ZERO);
    }
    if let Ok(plain_secs) = trimmed.parse::<u64>() {
        return Ok(Duration::from_secs(plain_secs));
    }

    let mut total_secs = 0u64;
    let mut num_buf = String::new();
    let mut matched_unit = false;

    for ch in trimmed.chars() {
        if ch.is_ascii_digit() {
            num_buf.push(ch);
            continue;
        }
        if num_buf.is_empty() {
            return Err(tr_format!(
                "invalid duration '{input}': unexpected '{ch}'",
                "时长“{input}”无效，遇到意外字符“{ch}”"
            ));
        }
        let val: u64 = num_buf.parse().map_err(|e| {
            tr_format!(
                "invalid number in duration '{input}': {e}",
                "时长“{input}”中的数字无效：{e}"
            )
        })?;
        num_buf.clear();

        let mult = match ch {
            's' | 'S' => 1u64,
            'm' | 'M' => 60,
            'h' | 'H' => 3_600,
            'd' | 'D' => 86_400,
            _ => {
                return Err(tr_format!(
                    "unknown unit '{ch}' in duration '{input}' (use s, m, h, d)",
                    "时长“{input}”的单位“{ch}”无效，可使用 s、m、h、d"
                ));
            }
        };
        total_secs = total_secs.saturating_add(val.saturating_mul(mult));
        matched_unit = true;
    }

    if !num_buf.is_empty() || !matched_unit {
        return Err(tr_format!(
            "invalid duration '{input}' (example: 15m, 1h30m)",
            "时长“{input}”无效，示例：15m、1h30m"
        ));
    }

    Ok(Duration::from_secs(total_secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_duration_handles_units_and_compounds() {
        assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
        assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse_duration("15m").unwrap(), Duration::from_mins(15));
        assert_eq!(parse_duration("1h30m").unwrap(), Duration::from_mins(90));
        assert_eq!(parse_duration("2d").unwrap(), Duration::from_hours(48));
        assert!(parse_duration("abc").is_err());
    }
}
