# NativeKit

[![Native tests](https://github.com/Orivelle-Labs/NativeKit/actions/workflows/test.yml/badge.svg?branch=main)](https://github.com/Orivelle-Labs/NativeKit/actions/workflows/test.yml)
[![Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

NativeKit 是一个按需启用的跨平台 Rust 原生应用基础库。桌面应用、命令行工具和后台进程可以独立使用文件发布、进程互斥、窗口定位和当前用户数据保护。调用方保留窗口框架、数据格式和进程生命周期的控制权。

**Rust 1.89+** · 单个 crate · 默认不启用任何功能 · 默认零第三方依赖

| Cargo feature | 解决的问题 | 支持范围 |
| --- | --- | --- |
| [`geometry`](src/geometry.rs) | 将面板放在锚点附近，适配工作区、负坐标和像素取整 | 纯计算，无窗口框架依赖 |
| [`locking`](src/locking.rs) | 非阻塞共享锁和独占锁，区分锁竞争和 I/O 故障 | Rust 标准库文件锁 |
| [`filesystem`](src/filesystem.rs) | 检查目录和文件权限，校验文件身份，原子发布完整文件 | Windows、macOS、Linux 本地文件系统 |
| [`protection`](src/protection.rs) | 按用途保护当前用户的数据，限制输入输出长度，清理明文缓冲区 | Windows DPAPI，其他平台对有效请求返回 `Unsupported` |

`geometry` 和 `locking` 可一起使用，仍然没有第三方依赖。`filesystem` 在 macOS 和 Linux 上只引入 `libc`，在 Windows 上使用 `windows-sys`。`protection` 使用 `zeroize`，在 Windows 上复用同一套系统绑定。

构建和测试阶段可单独使用[验收工具](docs/verification.md)。Node.js 22+ 用于核对交付文件、汇总同一构建和文件的检查回执。Windows 桌面会话中的 PowerShell 7 用于检查窗口响应和进程退出码。工具无需第三方包，也不会被链接进应用。

## 从一个功能开始

NativeKit 通过 Git 分发，`orivelle-native` 不发布到 crates.io。下例供开发试用，仅启用几何定位。复现已验证的开发构建时可用 `rev` 固定完整提交号。应用应提交 `Cargo.lock`。

```toml
[dependencies]
orivelle-native = { git = "https://github.com/Orivelle-Labs/NativeKit", default-features = false, features = ["geometry"] }
```

下面的示例让面板从图标上方展开，并在右侧保留 8 像素边距。

```rust
use orivelle_native::geometry::{Grid, Options, Rect, Side, Size, place};

let panel = place(
    Rect::new(1880., 1040., 24., 24.),
    Rect::new(0., 0., 1920., 1032.),
    Size::new(366., 438.),
    Options {
        side: Side::Above,
        grid: Grid::WholePixels,
        gap: 8.,
        margin: 8.,
        ..Options::default()
    },
).unwrap();
assert_eq!(panel.rect, Rect::new(1546., 586., 366., 438.));
```

切换显示器时，先用目标屏幕的缩放比例将所有输入转换为同一单位。使用整数像素时，先转换再定位。保留逻辑坐标时，分别对左右边界和上下边界取整，再相减得到尺寸。

## 版本与兼容性

正式接入时，从[版本标签](https://github.com/Orivelle-Labs/NativeKit/tags)选择通过验收的 `vX.Y.Z`，用 [Cargo 的 `tag` 参数](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html#choice-of-commit)固定版本，验收工具也取自同一标签。以下示例仅在 `v0.1.0` 标签创建后可用。

```toml
[dependencies]
orivelle-native = { git = "https://github.com/Orivelle-Labs/NativeKit", tag = "v0.1.0", default-features = false, features = ["geometry"] }
```

- 已有标签保持原指向。修复使用新的补丁版本，具体变化见[变更记录](CHANGELOG.md)。
- `0.1.x` 保持 Rust 公开 API、Cargo 功能名、PowerShell 参数、命令行参数和退出码语义兼容。破坏性调整留到 `0.2.0`。
- `nativekit.plan/v1`、`nativekit.manifest/v1` 和 `nativekit.receipt/v1` 分别标识文件规则、清单和回执。`0.1.x` 保持这些格式兼容。验证器会拒绝未知字段，需要改变字段集合时应使用新的 `schema` 标识。

## 使用约定

**文件和锁**　从可信父目录创建私有工作目录，或按指定策略打开已有目录。后续操作只接受直接子文件名。子文件名以 `.nativekit-` 开头时会返回 `InvalidInput`，此保留前缀不区分大小写。默认写入先同步数据，目标已存在时拒绝覆盖。需要替换时显式选择 `PublishMode::Replace`。收到 `WriteError::AfterPublish` 表示改名已完成，应先核对结果再决定是否重试。

- `Private` 和 `TrustedWriters` 分别用于私有数据和允许其他用户读取的文件。Unix 检查所有者和权限位，macOS 对额外的非空 ACL 采取保守拒绝策略。Windows 检查句柄上的所有者和 DACL。
- Windows 需要支持持久 ACL、文件 ID 和相应改名操作的本地卷，建议使用现代 NTFS。请求 `DataAndDirectory` 会在发布前返回 `Unsupported`。Linux 和 macOS 的无覆盖改名同样要求文件系统支持。
- 使用独立的稳定锁文件。持锁期间保留守卫，不替换锁文件。应用负责协调同一身份下的并发写入及启动交接。避免对运行中的数据库和日志文件使用这些接口。

**数据保护**　`seal` 和 `open` 使用相同的非空上下文，保留原始 DPAPI 密文格式。为明文和密文分别设置上限。应用负责凭据存储、用途标识、记录校验和迁移。密钥串存取与当前用户密文保护是不同的能力。

## 验证

```sh
cargo test --locked --all-features
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo fmt --all --check
cargo doc --locked --all-features --no-deps --open
```

[原生测试](.github/workflows/test.yml)覆盖 macOS、Linux 和 Windows，检查功能开关、运行时依赖、兼容性和文档示例。测试在项目的 `target/` 内创建临时文件。Windows 互操作测试使用系统自带的 Windows PowerShell 和合成数据。库本身不启动 PowerShell。

跨账户检查默认关闭。仅在本仓库手动运行 **Native tests** 并勾选 `check_user_scope` 时，一次性 GitHub 托管 Windows 虚拟机会创建一个临时普通账户。检查先确认两个账户各自的 DPAPI 可用，再确认第二个账户无法读取第一个账户的合成记录，最后删除临时账户。常规推送、拉取请求和本地 Cargo 测试均不创建账户。

## 许可

[Apache License 2.0](LICENSE) · [NOTICE](NOTICE)
