//! `disktree`: find what is eating a volume, mark it, and remove it.
//!
//! The window opens on a treemap of the scanned root — the home directory
//! unless another path is given — with a breadcrumb bar, a selection line, and a
//! live free-space meter. Marking is non-destructive until the review screen
//! is confirmed.

// A window, not a console program: on Windows, opening it from Explorer or
// the Start menu should not bring a console window along. `main` attaches to
// the console of a terminal it was started from, so `--help` and errors still
// reach one. Ignored elsewhere.
#![windows_subsystem = "windows"]

mod app_menu;
mod appearance;
mod git;
mod marks;
mod palette;
mod state;
#[cfg(test)]
mod tests;
mod treemap_view;
mod ui;
mod views;
mod widgets;

use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::{
    io::IsTerminal as _,
    os::unix::process::CommandExt as _,
    process::{Command, Stdio},
};

use anyhow::{Context as _, Result};
use disktree_core::locale::tr;
use disktree_core::scan::ScanOptions;
use disktree_core::tr_format;
use gpui_kit::{AppContext as _, WindowOptions, px, size};
use state::Disktree;

/// What the command line asked for.
#[derive(Debug)]
struct Args {
    root: PathBuf,
    remote: Option<String>,
    remote_disk: bool,
    check: bool,
    choose_root: bool,
    options: ScanOptions,
    depth: u32,
}

const USAGE: &str = "\
disktree — a treemap of what is using your disk

usage: disktree [OPTIONS] [PATH]
       disktree ssh HOST [OPTIONS] [PATH]
       disktree extract-scanner ARCH OUTPUT

Linux packaged builds deploy an embedded static disktree-cli over SSH on demand.
Unbundled development builds need disktree-cli on the remote PATH or in
~/.local/bin. ARCH for extraction is x86_64 or aarch64.
SSH uses your config, keys and agent; password prompts use the terminal.
Remote sessions are read-only: mark, export list/prompt/delete script.
Use --check with ssh to deploy and scan without opening a window.

arguments:
  PATH              directory to scan (default: your home directory)

Without PATH, disktree scans your home directory directly, largest first.
Press v (or click the source button) to switch folders, disks, or an SSH host.
With `disktree ssh HOST` and no PATH, root selection opens for that host.
Space marks the selected tile, Enter opens it, c reviews the marked list,
? lists every key.

options:
  -a, --apparent-size   measure apparent length instead of allocated blocks
  -l, --follow-links    follow symlinks (local scans only)
  -H, --no-hidden       skip dotfiles and dot-directories
  -D, --disk            scan the whole disk the home directory is on
  -X, --cross-filesystems
                        also measure other disks, network shares and pseudo
                        filesystems mounted below PATH (local only; off by default)
  -d, --depth N         how many levels to draw at once (1-6, default 4)
      --scan-threads N  fixed scan workers (default: automatic heuristic)
      --metric files    rank by file count instead of bytes
  -h, --help            show this help
";

const USAGE_ZH: &str = "\
disktree — 用矩形树图查看磁盘占用

用法：disktree [OPTIONS] [PATH]
      disktree ssh HOST [OPTIONS] [PATH]
      disktree extract-scanner ARCH OUTPUT

Linux 打包版本可按需通过 SSH 部署内置的静态 disktree-cli。
如使用未打包的开发版本，请将 disktree-cli 放到远程主机的 PATH 中
或 ~/.local/bin 下。提取扫描器时，ARCH 为 x86_64 或 aarch64。
SSH 使用你的配置、密钥和代理。密码在终端中输入。
远程会话为只读，可标记项目并导出清单、提示词或删除脚本。
与 ssh 一起使用 --check 可部署并扫描，无需打开窗口。

参数
  PATH                  要扫描的目录（默认为主目录）

不指定 PATH 时，直接扫描主目录，按占用从大到小显示。
按 v 或点击来源按钮可切换文件夹、磁盘或 SSH 主机。
disktree ssh HOST 未指定 PATH 时，将打开该主机的位置选择器。
按空格标记方块，按 Enter 打开，按 c 复核标记清单，按 ? 查看快捷键。

选项
  -a, --apparent-size   统计逻辑大小（文件长度）
  -l, --follow-links    跟随符号链接（仅本地扫描）
  -H, --no-hidden       跳过以点开头的文件和目录
  -D, --disk            扫描主目录所在的整个磁盘
  -X, --cross-filesystems
                        一并扫描 PATH 下挂载的磁盘、网络共享和伪文件系统
                        （仅本地扫描，默认关闭）
  -d, --depth N         同时显示的目录层数（1–6，默认 4）
      --scan-threads N  指定扫描线程数（默认自动决定）
      --metric files    按文件数排序
  -h, --help            显示帮助
";

fn main() -> Result<()> {
    #[cfg(windows)]
    console::attach();
    let outcome = run();
    #[cfg(windows)]
    console::detach();
    outcome
}

fn run() -> Result<()> {
    if extract_scanner()? {
        return Ok(());
    }
    let args = parse_args(std::env::args_os().skip(1))?;

    if args.check {
        let host = args.remote.as_deref().context(tr(
            "--check requires disktree ssh HOST",
            "--check 需要与 disktree ssh HOST 一起使用",
        ))?;
        let scan = disktree_core::remote::RemoteScan::spawn(
            host,
            &disktree_core::remote::Request {
                root: (!args.root.as_os_str().is_empty())
                    .then(|| args.root.clone()),
                disk: args.remote_disk,
                options: args.options,
            },
        )?;
        loop {
            if let Some(result) = scan.poll() {
                let snapshot = result?;
                println!(
                    "{}",
                    tr_format!(
                        "{}:{} — {} bytes, {} files, {} directories",
                        "{}:{} · {} 字节 · {} 个文件 · {} 个目录",
                        host,
                        snapshot.header.root.display(),
                        snapshot.tree.bytes,
                        snapshot.tree.files,
                        snapshot.tree.dirs
                    )
                );
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    // When the app executable is reached through the command-line symlink,
    // cmux sends SIGTERM to its foreground process group as AppKit takes
    // focus. Spawn once into a separate group before AppKit starts. Restrict
    // this to interactive cmux sessions so scripts retain normal foreground
    // lifetime; the marker prevents the child from spawning recursively.
    #[cfg(target_os = "macos")]
    if std::io::stdin().is_terminal()
        && std::env::var_os("CMUX_SURFACE_ID").is_some()
        && std::env::var_os("DISKTREE_CMUX_DETACHED").is_none()
    {
        Command::new(std::env::current_exe().context("find disktree")?)
            .args(std::env::args_os().skip(1))
            .env("DISKTREE_CMUX_DETACHED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Zero makes the child the leader of a new process group.
            .process_group(0)
            .spawn()
            .context("start disktree")?;
        return Ok(());
    }

    let root = args.root.clone();
    let depth = args.depth;
    let title_root = root.clone();
    let title_style =
        disktree_core::path_style::PathStyle::of(args.remote.is_some());

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_omarchy::init(cx);
            appearance::follow_desktop_face(cx);
            app_menu::install(cx);
            let home = std::env::home_dir();
            let native_look = appearance::follows_system(home.as_deref());
            if native_look {
                appearance::apply(cx.window_appearance(), cx);
            }
            let options = args.options;
            let root_for_app = root.clone();
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                            gpui_kit::Bounds::new(
                                gpui_kit::point(px(120.), px(90.)),
                                size(px(1440.), px(900.)),
                            ),
                        )),
                        titlebar: Some(gpui_kit::TitlebarOptions {
                            title: Some(
                                format!(
                                    "disktree · {}",
                                    marks::display_path(
                                        &title_root,
                                        home.as_deref(),
                                        title_style,
                                    )
                                )
                                .into(),
                            ),
                            ..Default::default()
                        }),
                        // Wayland app id. Hyprland reports it as the window
                        // class, and the desktop entry's StartupWMClass and
                        // the documented window rule both match `disktree`.
                        // Left unset, the class is empty and that rule never
                        // matches.
                        app_id: Some("disktree".to_owned()),
                        // Below this the treemap stops being readable, so ask
                        // the compositor not to go there.
                        window_min_size: Some(size(px(900.), px(600.))),
                        ..Default::default()
                    },
                    move |window, cx| {
                        if native_look {
                            appearance::follow(window);
                        }
                        cx.new(|cx| {
                            if args.choose_root {
                                Disktree::choose(
                                    options,
                                    depth,
                                    args.remote.clone(),
                                    cx,
                                )
                            } else {
                                Disktree::open(
                                    root_for_app.clone(),
                                    options,
                                    depth,
                                    args.remote.clone(),
                                    args.remote_disk,
                                    cx,
                                )
                            }
                        })
                    },
                )
                .expect("open the disktree window");

            // The treemap owns the keyboard from the first frame; there is no
            // text field to focus first.
            let _ = window.update(cx, |this, window, cx| {
                let focus = this.focus.clone();
                window.focus(&focus, cx);
            });
            cx.activate(true);
        });
    Ok(())
}

/// Extraction works without a display or GPUI initialization.
fn extract_scanner() -> Result<bool> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|arg| arg != "extract-scanner") {
        return Ok(false);
    }
    anyhow::ensure!(
        args.len() == 3,
        tr(
            "usage: disktree extract-scanner ARCH OUTPUT",
            "用法：disktree extract-scanner ARCH OUTPUT",
        )
    );
    let archive = disktree_core::payload::Archive::current()?.context(tr(
        "no embedded scanners; build with cargo xtask portable",
        "没有内置扫描器，请运行 cargo xtask portable 构建",
    ))?;
    let arch = args[1].to_str().context(tr(
        "ARCH must be x86_64 or aarch64",
        "ARCH 必须为 x86_64 或 aarch64",
    ))?;
    let (_, bytes) = archive.load(arch)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[2])?;
    std::io::Write::write_all(&mut output, &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        output.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }
    println!(
        "{}",
        tr_format!(
            "Extracted Linux {arch} scanner to {}",
            "已将 Linux {arch} 扫描器提取到 {}",
            PathBuf::from(&args[2]).display()
        )
    );
    Ok(true)
}

/// Read the command line, program name already skipped.
fn parse_args(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args> {
    let mut root: Option<PathBuf> = None;
    let mut options = ScanOptions::default();
    let mut depth = 4_u32;
    let mut disk = false;
    // `std::env::args` panics on a name that is not Unicode, and a path is
    // any name: a restart as administrator hands the root back exactly as
    // it was, so the caller passes `args_os`.
    let text = |value: Option<std::ffi::OsString>, need: &str| {
        value
            .and_then(|value| value.into_string().ok())
            .with_context(|| need.to_owned())
    };
    let mut check = false;
    let mut args = args.peekable();
    let remote = if args.peek().is_some_and(|arg| arg == "ssh") {
        args.next();
        let host = text(
            args.next(),
            tr(
                "ssh needs a host, e.g. disktree ssh dev",
                "请指定 SSH 主机，例如 disktree ssh dev",
            ),
        )?;
        disktree_core::remote::validate_host(&host)?;
        Some(host)
    } else {
        None
    };

    while let Some(arg) = args.next() {
        match arg.to_str().unwrap_or_default() {
            "-h" | "--help" => {
                println!("{}", tr(USAGE, USAGE_ZH));
                std::process::exit(0);
            }
            "-a" | "--apparent-size" => options.apparent_size = true,
            "-l" | "--follow-links" => options.follow_links = true,
            "-H" | "--no-hidden" => options.include_hidden = false,
            // Staying on one volume is the default; the flag is kept so
            // old invocations still work.
            "-x" | "--one-filesystem" => options.one_filesystem = true,
            "-X" | "--cross-filesystems" => options.one_filesystem = false,
            "-D" | "--disk" => disk = true,
            "--check" => check = true,
            "-d" | "--depth" => {
                let need = tr("--depth needs a number", "--depth 需要数字参数");
                let value = text(args.next(), need)?;
                depth = value.parse().context(need)?;
                anyhow::ensure!(
                    (1..=6).contains(&depth),
                    tr("--depth must be 1 to 6", "--depth 必须在 1 到 6 之间")
                );
            }
            "--scan-threads" => {
                let need = tr(
                    "--scan-threads needs a positive integer",
                    "--scan-threads 需要正整数",
                );
                let value = text(args.next(), need)?;
                let threads: usize = value.parse().context(need)?;
                anyhow::ensure!(
                    threads > 0,
                    tr(
                        "--scan-threads must be positive",
                        "--scan-threads 必须大于 0"
                    )
                );
                options.threads = Some(threads);
            }
            "--metric" => {
                let value = text(
                    args.next(),
                    tr("--metric needs a value", "--metric 需要参数值"),
                )?;
                options.metric = match value.as_str() {
                    "files" => disktree_core::tree::Metric::Files,
                    "bytes" | "size" => disktree_core::tree::Metric::Bytes,
                    other => anyhow::bail!(tr_format!(
                        "unknown metric {other}; try bytes or files",
                        "未知的统计指标 {other}，可用值为 bytes 或 files"
                    )),
                };
            }
            // Launch Services added a process serial number when opening an
            // app from Finder until OS X 10.9, and some launchers still do.
            other if other.starts_with("-psn_") => {}
            other if other.starts_with('-') => {
                let usage = tr(USAGE, USAGE_ZH);
                anyhow::bail!(tr_format!(
                    "unknown option {other}\n\n{usage}",
                    "未知选项 {other}\n\n{usage}"
                ));
            }
            _ => {
                anyhow::ensure!(
                    root.is_none(),
                    tr("only one path can be scanned", "每次只能扫描一个路径")
                );
                root = Some(PathBuf::from(arg));
            }
        }
    }

    anyhow::ensure!(
        !(disk && root.is_some()),
        tr(
            "--disk and a PATH cannot be combined",
            "--disk 与 PATH 不能同时指定"
        )
    );
    let choose_root = remote.is_some() && root.is_none() && !disk && !check;
    if remote.is_some() {
        // SSH hosts are Unix: a root such as `C:\x` names nothing there, and
        // a relative one would be resolved against an unknown directory.
        if let Some(root) = &root {
            anyhow::ensure!(
                disktree_core::remote::is_remote_absolute(root),
                tr(
                    "an SSH path must start with /, as on the Unix host",
                    "SSH 路径须使用远程 Unix 主机上的绝对路径，以 / 开头",
                )
            );
        }
        return Ok(Args {
            root: root.unwrap_or_default(),
            remote,
            remote_disk: disk,
            check,
            choose_root,
            options,
            depth,
        });
    }
    let home = std::env::home_dir();
    let root = match root {
        _ if disk => home
            .as_deref()
            .and_then(disktree_core::space::volume_root_for)
            .unwrap_or_else(|| PathBuf::from("/")),
        Some(root) => root,
        None => home.unwrap_or_default(),
    };
    // Store the depth as the initial view setting rather than a scan option: it
    // is a display choice the run-time `[` and `]` keys also change.
    // Canonical, so a later widening recognises this tree in the wider walk;
    // through dunce, so Windows gets `C:\Users\…` rather than the `\\?\C:\…`
    // form nothing else is written in.
    let root = if choose_root {
        root
    } else {
        let root = dunce::canonicalize(&root).unwrap_or(root);
        let metadata = std::fs::metadata(&root).with_context(|| {
            tr_format!("cannot read {}", "无法读取 {}", root.display())
        })?;
        anyhow::ensure!(
            metadata.is_dir(),
            tr_format!("{} is not a directory", "{} 不是目录", root.display())
        );
        root
    };

    Ok(Args {
        root,
        remote: None,
        remote_disk: false,
        check,
        choose_root,
        options,
        depth: depth.clamp(1, 6),
    })
}

/// The console of the terminal disktree was started from, if any: a
/// windowed program on Windows gets none of its own.
#[cfg(windows)]
mod console {
    #![allow(
        unsafe_code,
        reason = "two Win32 calls that take no pointers to get wrong"
    )]

    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, FreeConsole,
    };

    /// Borrow the parent's console so printed text reaches it. Does
    /// nothing when started from Explorer, which has none.
    pub fn attach() {
        // SAFETY: takes a process id by value, and failure only means
        // there was no console to attach to.
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }

    /// Let go of it again, so the shell redraws its prompt.
    pub fn detach() {
        // SAFETY: no arguments; a process without a console is left as is.
        unsafe {
            FreeConsole();
        }
    }
}

#[cfg(test)]
mod argument_tests {
    use super::*;

    fn arguments(extra: &[&str]) -> impl Iterator<Item = std::ffi::OsString> {
        extra
            .iter()
            .copied()
            .chain(std::iter::once("."))
            .map(std::ffi::OsString::from)
    }

    #[test]
    fn worker_budget_defaults_to_heuristic_and_allows_override() {
        let args = parse_args(arguments(&[])).expect("defaults");
        assert_eq!(args.options.threads, None);
        let args =
            parse_args(arguments(&["--scan-threads", "4"])).expect("custom");
        assert_eq!(args.options.threads, Some(4));
    }

    #[test]
    fn local_defaults_to_home_while_bare_ssh_asks_for_a_root() {
        let parse = |args: &[&str]| {
            parse_args(args.iter().map(std::ffi::OsString::from)).unwrap()
        };
        assert!(!parse(&[]).choose_root);
        assert!(parse(&["ssh", "dev"]).choose_root);
        assert!(!parse(&["."]).choose_root);
        assert!(!parse(&["--disk"]).choose_root);
        assert!(!parse(&["ssh", "dev", "/only-on-server"]).choose_root);
        assert!(!parse(&["ssh", "dev", "--check"]).choose_root);
    }

    #[test]
    fn ssh_keeps_worker_options_without_inspecting_the_remote_root() {
        let args = parse_args(
            [
                "ssh",
                "dev",
                "--check",
                "--scan-threads",
                "4",
                "/only-on-the-remote-machine",
            ]
            .into_iter()
            .map(std::ffi::OsString::from),
        )
        .expect("remote arguments");
        assert_eq!(args.remote.as_deref(), Some("dev"));
        assert!(args.check);
        assert_eq!(args.options.threads, Some(4));
        assert_eq!(args.root, PathBuf::from("/only-on-the-remote-machine"));
        for root in ["relative", r"C:\Users", r"\srv"] {
            assert!(
                parse_args(
                    ["ssh", "dev", root]
                        .into_iter()
                        .map(std::ffi::OsString::from),
                )
                .is_err(),
                "{root} is not a path on a Unix host"
            );
        }

        let args = parse_args(
            ["ssh", "dev", "--disk"]
                .into_iter()
                .map(std::ffi::OsString::from),
        )
        .expect("remote volume");
        assert!(args.remote_disk);
        assert!(args.root.as_os_str().is_empty());
        assert_eq!(args.options.threads, None);
    }

    // APFS rejects these filename bytes; Linux filesystems permit them.
    #[cfg(target_os = "linux")]
    #[test]
    fn worker_options_preserve_a_non_unicode_root() {
        use std::os::unix::ffi::OsStringExt as _;

        let temp = tempfile::TempDir::new().expect("tempdir");
        let root = temp
            .path()
            .join(std::ffi::OsString::from_vec(vec![b'r', 0xff]));
        std::fs::create_dir(&root).expect("directory");
        let args = parse_args(
            [
                std::ffi::OsString::from("--scan-threads"),
                std::ffi::OsString::from("4"),
                root.clone().into_os_string(),
            ]
            .into_iter(),
        )
        .expect("native path");
        assert_eq!(args.root, dunce::canonicalize(root).expect("root"));
        assert_eq!(args.options.threads, Some(4));
    }

    #[test]
    fn invalid_worker_budgets_are_rejected() {
        for extra in [vec!["--scan-threads", "0"], vec!["--scan-threads", "-1"]]
        {
            assert!(parse_args(arguments(&extra)).is_err());
        }
    }
}
