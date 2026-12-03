# disktree 简体中文使用说明

[English](README.md)

disktree 用矩形树图展示磁盘占用。方块越大，占用空间或包含的文件越多。你可以逐级查看目录、标记要清理的项目、复核清单，并查看预计释放的空间。

## 界面语言

桌面端和 `disktree-cli` 启动时会读取系统的首选语言。简体中文环境会显示中文，其他语言环境会显示英文。设置环境变量 `DISKTREE_LANG` 可以覆盖系统设置，`zh-CN` 选择简体中文，`en` 选择英文。

在 Linux 或 macOS 终端中运行以下命令。

```sh
DISKTREE_LANG=zh-CN disktree
DISKTREE_LANG=zh-CN disktree-cli --help
```

在 Windows PowerShell 中运行以下命令。

```powershell
$env:DISKTREE_LANG = 'zh-CN'
.\disktree.exe
.\disktree-cli.exe --help
```

Windows 如需从开始菜单启动中文界面，可以在用户环境变量中将 `DISKTREE_LANG` 设为 `zh-CN` 后重新打开应用。Linux 上如果汉字显示为空框，请安装支持简体中文的字体，例如 Noto Sans CJK SC。

## 安装

请使用包含简体中文支持的构建。这里的源码安装命令在项目目录运行，需要 Rust 1.97 或更新版本。各平台的软件包命名可参阅[原项目发布页](https://github.com/tobi/disktree/releases/latest)。

| 平台 | 安装包 | 从源码安装 |
| --- | --- | --- |
| Linux（含 Omarchy） | 解压相应架构的 Linux 压缩包并运行 `./install.sh` | 安装两个 musl 目标后运行 `make install` |
| macOS 11 或更新版本 | 解压后将 `disktree.app` 拖到“应用程序” | 安装 Xcode 命令行工具后运行 `make install` |
| Windows 10 或 11 | 运行对应架构的 `-setup.exe`，或解压 ZIP 后运行 `disktree.exe`。ARM 版本需要 Windows 11 | 安装 MSVC C++ 工具链后运行 `cargo build --release -p disktree-app -p disktree-cli`，二进制位于 `target\release` |

Linux 构建需要 Wayland 或 X11、可用的 Vulkan 驱动和项目 CI 中列出的系统开发库。运行以下命令可构建带内置 SSH 扫描器的版本。

```sh
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
make install
```

Linux 默认将程序、桌面入口和图标安装到 `~/.local`。macOS 默认将应用安装到 `~/Applications`，并将终端入口放到 `~/.local/bin`。Linux 或 macOS 若只需命令行程序，可运行 `make install-cli`。

macOS 可能会限制应用读取邮件、信息、其他应用数据和废纸篓。需要扫描受限位置时，可在“系统设置 → 隐私与安全性 → 完全磁盘访问权限”中授权，再重新打开应用。通过终端启动时，应给终端应用授权。

## 桌面端

直接运行 `disktree` 扫描主目录。也可以指定一个目录，或用 `--disk` 扫描主目录所在的整个磁盘。按 `v` 可选择本机目录、存储卷或 SSH 主机。

```sh
disktree
disktree ~/Downloads
disktree --disk
disktree --help
```

- **顶部路径栏**可跳转到上级目录，点击扫描根目录之上的路径会扩大扫描范围。用“大小”“文件数”“修改时间”切换视图。
- **矩形树图**用颜色区分数据类型，斜线表示可能适合清理的空间。“修改时间”模式改用颜色表示距离最近一次写入的时间。
- **侧栏**显示选中项、清理建议、标记清单和存储卷空间。拖动侧栏边缘可调整宽度。
- **扫描期间**可查看已读取的文件数、目录数和占用空间。实时预览中的目录大小尚未统计完毕，只能查看。

### 快捷键

| 按键 | 操作 |
| --- | --- |
| 空格 / `x` | 标记或取消标记指向的方块 |
| Ctrl + 点击（macOS 为 ⌘ + 点击） | 标记并保留当前选中项 |
| Enter / Backspace | 打开选中的目录 / 返回上一级 |
| 方向键 / Tab | 在方块之间移动 / 选择下一个较小的同级项目 |
| Alt + ← / Alt + → | 按浏览历史返回 / 前进 |
| 滚轮 / Shift + 滚轮 | 缩放并进入目录 / 平移放大后的视图 |
| `-`、`=`、`0` | 缩小、放大、重置视图 |
| `[`、`]` | 减少、增加同时绘制的目录层数 |
| `/` | 按名称筛选。Enter 仅显示匹配项，Esc 清除筛选 |
| `t` / `d` / `i` | 切换显示模式 / 切换统计口径 / 显示或隐藏隐藏项 |
| `v` / `g` | 选择扫描位置 / 扫描整个磁盘 |
| `r` / Esc | 重新扫描 / 停止正在进行的扫描 |
| `o` | 在系统文件管理器中显示 |
| `c` / `?` / `q` | 复核标记清单 / 显示快捷键 / 退出 |

### 复核与清理

标记只记录清理对象。标记整个目录时，也会覆盖其中的标记项。按 `c` 打开清单并核对路径、存储卷和预计释放空间。

| 复核页操作 | 按键 | 行为 |
| --- | --- | --- |
| 移到回收站 | `m` | 使用可用的系统回收站，清空前可以恢复 |
| 永久删除 | `p` | 先显示确认框，确认后永久删除 |
| 执行当前操作 | Enter | 按选中的方式清理 |
| 取消全部标记 | `!` | 清除标记清单 |
| 保存清单 / 复制为提示词 | `s` / `a` | 导出路径清单 / 复制路径与清理说明 |
| 返回 | Esc | 回到矩形树图 |

清理结束后会重新扫描并显示实际释放的空间。扫描根目录、主目录及其上级、受保护的系统目录和挂载点不能清理。清理范围限于已标记且通过检查的路径。

## SSH 远程扫描

```sh
disktree ssh dev
disktree ssh user@server /var
disktree ssh dev --disk
disktree ssh dev --check /var/log
```

打包后的 Linux 版可按需部署内置的 x86-64 或 ARM64 扫描器。开发版或未内置扫描器的版本，需要在服务器上用 `make install-cli` 安装 `disktree-cli`，使其位于远程非交互式 SSH 的 `PATH` 中或 `~/.local/bin` 下。SSH 使用你的现有配置、密钥和代理。需要密码时，请从终端启动。

远程会话为只读。复核页可保存清单、复制提示词或导出 GNU/Linux 删除脚本。运行导出的脚本时，默认只预览。若另行执行删除，脚本会在远端核对主机名和机器 ID，核对失败会停止。远程卷的可用空间为扫描时的值，按 `r` 刷新。

## 命令行

```sh
disktree-cli ~/Downloads
disktree-cli ~/Downloads --json --top 10
disktree-cli ~/Downloads --ndjson --swr
disktree-cli cache status
disktree-cli cache prune --older-than 24h
```

终端交互界面支持目录导航、筛选、排序、标记和导出路径。按 `?` 查看快捷键。脚本集成可使用 `--json` 或 `--ndjson`。这些格式的字段名和数据格式与界面语言无关。

## 统计口径

- **实际占用**是默认口径，统计文件分配的磁盘块。**逻辑大小**统计文件长度，可用 `-a` 切换。文件系统压缩、稀疏文件和写时复制等因素会影响实际释放的空间。
- 默认包含隐藏项。同一文件系统上的多个硬链接只计一次占用。默认扫描不会跟随符号链接。
- 预计释放空间仅计入当前存储卷中的标记项。跨卷扫描时，其他卷上的标记会单独提示。
- Windows 上，用管理员权限扫描整个 NTFS 卷可直接读取主文件表。启用符号链接跟随后使用普通扫描。macOS 上，可清除空间和快照可能导致系统“访达”显示的空间与应用中的统计不同。

开发命令、扫描器实现和各平台细节见[英文文档](README.md)。项目使用 [MIT 许可证](LICENSE)。
