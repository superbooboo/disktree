//! `disktree-cli`: fast terminal disk usage explorer (Ratatui TUI + JSON mode)
//! backed by `disktree-scanner`.

mod cli;
mod format;
mod json_out;
mod stdio;
mod tui;

use disktree_core::locale::tr;
use disktree_core::tr_format;
use std::io::{self, IsTerminal as _, Write as _};
use std::path::PathBuf;

use anyhow::Result;
use disktree_scanner::{
    Freshness, HostKey, ScanEvent, Scanner, StorageMode, space_info,
};
use serde::Serialize;

use crate::cli::{CacheAction, Cli, Command};
use crate::format::{human_age, human_bytes};
use crate::json_out::{build_document, write_ndjson_line, write_pretty};

fn main() -> Result<()> {
    // Fast-path SSH remote protocol mode: skips clap/TUI startup and installs
    // kernel resource limits before reading stdin.
    let raw_args: Vec<std::ffi::OsString> =
        std::env::args_os().skip(1).collect();
    if raw_args.len() == 1
        && (raw_args[0] == "--connected" || raw_args[0] == "--stdio-v1")
    {
        return stdio::serve_stdio_v1().map_err(Into::into);
    }

    let args = Cli::parse_args();
    let policy = args.cache_policy();
    let mode = args.storage_mode();

    if let Some(command) = &args.command {
        return run_subcommand(command, mode, policy);
    }

    let root = match &args.path {
        Some(path) => path.clone(),
        None => std::env::current_dir()?,
    };
    let canonical_root = root.canonicalize().unwrap_or(root);
    let options = args.scan_options();
    let metric = args.metric();

    let scanner = Scanner::new(mode, policy)?;

    // Targeted `--revalidate` paths invalidate before opening so they are
    // refreshed while untouched fresh siblings stay cached.
    if !args.revalidate_paths.is_empty() {
        let _ = scanner.invalidate(&HostKey::Local, &args.revalidate_paths)?;
    }

    // Bounded-memory streaming mode (`--stream` or `--mode stream`).
    if args.stream || matches!(args.storage_mode(), StorageMode::Streaming) {
        let mut stdout = io::BufWriter::new(io::stdout().lock());
        scanner.stream(&canonical_root, &options, None, |item| {
            write_ndjson_line(&mut stdout, &item)
        })?;
        stdout.flush()?;
        return Ok(());
    }

    let space = space_info(&canonical_root).ok();

    // Structured JSON mode (`--json`).
    if args.json {
        let snapshot = scanner.scan_blocking(
            &canonical_root,
            options,
            policy,
            args.stale_ok,
        )?;
        let doc = build_document(
            &snapshot,
            metric,
            options.apparent_size,
            options.include_hidden,
            args.depth,
            args.top,
            space,
        );
        let mut stdout = io::BufWriter::new(io::stdout().lock());
        write_pretty(&mut stdout, &doc)?;
        stdout.flush()?;
        return Ok(());
    }

    // NDJSON mode (`--ndjson`, optionally emitting stale then live with `--swr`).
    if args.ndjson {
        let session = scanner.open_with(
            HostKey::Local,
            canonical_root,
            options,
            policy,
        )?;
        let mut stdout = io::BufWriter::new(io::stdout().lock());
        while let Ok(event) = session.recv() {
            match event {
                ScanEvent::Snapshot(snap) => {
                    let is_final = matches!(
                        snap.freshness,
                        Freshness::Fresh { .. } | Freshness::Live { .. }
                    );
                    if args.swr || args.stale_ok || is_final {
                        let doc = build_document(
                            &snap,
                            metric,
                            options.apparent_size,
                            options.include_hidden,
                            args.depth,
                            args.top,
                            space,
                        );
                        write_ndjson_line(&mut stdout, &doc)?;
                        stdout.flush()?;
                    }
                    if args.stale_ok || is_final {
                        session.cancel();
                        break;
                    }
                }
                ScanEvent::Error { message } => {
                    eprintln!("disktree-cli: {message}");
                }
                ScanEvent::Finished => break,
                _ => {}
            }
        }
        return Ok(());
    }

    // Non-TTY stdout without `--json`: print a concise ranked summary table.
    if !io::stdout().is_terminal() {
        let snapshot = scanner.scan_blocking(
            &canonical_root,
            options,
            policy,
            args.stale_ok,
        )?;
        print_plain_summary(
            &snapshot,
            options.apparent_size,
            options.include_hidden,
            args.top.unwrap_or(20),
        )?;
        return Ok(());
    }

    // Interactive Ratatui TUI.
    let session = scanner.open_with(
        HostKey::Local,
        canonical_root.clone(),
        options,
        policy,
    )?;
    let exported = tui::run_tui(
        &session,
        &canonical_root,
        options,
        scanner.active_mode(),
        scanner.fallback_reason(),
        space,
    )?;

    if !exported.is_empty() {
        let mut stdout = io::BufWriter::new(io::stdout().lock());
        for path in exported {
            writeln!(stdout, "{}", path.display())?;
        }
        stdout.flush()?;
    }

    Ok(())
}

fn run_subcommand(
    command: &Command,
    mode: StorageMode,
    policy: disktree_scanner::CachePolicy,
) -> Result<()> {
    let scanner = Scanner::new(mode, policy)?;
    match command {
        Command::Invalidate { paths, json } => {
            let report = scanner.invalidate(&HostKey::Local, paths)?;
            if *json {
                #[derive(Serialize)]
                struct Out<'a> {
                    paths: &'a [PathBuf],
                    invalidated_dirs: u64,
                    touched_ancestors: u64,
                }
                let mut stdout = io::stdout().lock();
                serde_json::to_writer_pretty(
                    &mut stdout,
                    &Out {
                        paths,
                        invalidated_dirs: report.invalidated_dirs,
                        touched_ancestors: report.touched_ancestors,
                    },
                )?;
                writeln!(stdout)?;
            } else {
                println!(
                    "{}",
                    tr_format!(
                        "Invalidated {} dir(s) ({} ancestor(s) marked stale).",
                        "已使 {} 个目录的缓存失效，并将 {} 个上级目录标记为过期。",
                        report.invalidated_dirs,
                        report.touched_ancestors
                    )
                );
            }
        }
        Command::Cache { action } => match action {
            CacheAction::Status { json } => {
                let stats = scanner.cache_stats()?;
                if *json {
                    let mut stdout = io::stdout().lock();
                    serde_json::to_writer_pretty(&mut stdout, &stats)?;
                    writeln!(stdout)?;
                } else {
                    println!(
                        "{}",
                        tr_format!(
                            "mode:         {:?}",
                            "存储方式：{:?}",
                            scanner.active_mode()
                        )
                    );
                    if let Some(path) = &stats.db_path {
                        println!(
                            "{}",
                            tr_format!(
                                "db_path:      {}",
                                "数据库路径：{}",
                                path.display()
                            )
                        );
                    }
                    println!(
                        "{}",
                        tr_format!(
                            "db_size:      {}",
                            "数据库大小：{}",
                            human_bytes(stats.db_bytes)
                        )
                    );
                    println!(
                        "{}",
                        tr_format!(
                            "hosts:        {}",
                            "主机数：{}",
                            stats.hosts
                        )
                    );
                    println!(
                        "{}",
                        tr_format!(
                            "indexed_dirs: {}",
                            "已索引目录数：{}",
                            stats.indexed_dirs
                        )
                    );
                    println!(
                        "{}",
                        tr_format!(
                            "chunks:       {}",
                            "数据块数：{}",
                            stats.chunks
                        )
                    );
                }
            }
            CacheAction::Clear { json } => {
                scanner.clear_cache()?;
                if *json {
                    println!(r#"{{"cleared":true}}"#);
                } else {
                    println!("{}", tr("Cache cleared.", "已清除缓存。"));
                }
            }
            CacheAction::Prune { older_than, json } => {
                let pruned = scanner.prune_cache(*older_than)?;
                if *json {
                    println!(r#"{{"pruned_chunks":{pruned}}}"#);
                } else {
                    println!(
                        "{}",
                        tr_format!(
                            "Pruned {pruned} expired chunk(s).",
                            "已删除 {pruned} 个过期缓存块。"
                        )
                    );
                }
            }
        },
    }
    Ok(())
}

fn print_plain_summary(
    snapshot: &disktree_scanner::ScanSnapshot,
    apparent: bool,
    include_hidden: bool,
    top_n: usize,
) -> io::Result<()> {
    let arena = &snapshot.arena;
    let root = arena.node(arena.root());
    let total = if apparent {
        root.apparent_bytes
    } else {
        root.allocated_bytes
    };
    let now = disktree_scanner::unix_now();
    let freshness_label = match &snapshot.freshness {
        Freshness::Fresh { .. } => tr("fresh", "最新").to_owned(),
        Freshness::Stale { newest_at, .. } => {
            tr_format!(
                "stale {}",
                "过期 {}",
                human_age(now.saturating_sub(*newest_at))
            )
        }
        Freshness::Partial { .. } => tr("partial", "部分结果").to_owned(),
        Freshness::Live { .. } => tr("live", "实时").to_owned(),
    };

    let mut stdout = io::BufWriter::new(io::stdout().lock());
    writeln!(
        stdout,
        "{}",
        tr_format!(
            "{}  {}  ({} files, {} dirs, {}, {} ms)",
            "{}  {}  （{} 个文件，{} 个目录，{}，{} 毫秒）",
            human_bytes(total),
            arena.root_path().display(),
            root.files,
            root.dirs,
            freshness_label,
            snapshot.stats.duration_ms,
        ),
    )?;

    for id in arena
        .children(arena.root())
        .filter(|&kid| include_hidden || !arena.node(kid).hidden())
        .take(top_n)
    {
        let node = arena.node(id);
        let bytes = if apparent {
            node.apparent_bytes
        } else {
            node.allocated_bytes
        };
        let suffix = if node.is_dir() { "/" } else { "" };
        writeln!(
            stdout,
            "  {:>10}  {}{suffix}",
            human_bytes(bytes),
            arena.name(id),
        )?;
    }
    stdout.flush()
}
