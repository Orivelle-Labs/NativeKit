# 变更记录

可用版本以 [Git 标签](https://github.com/Orivelle-Labs/NativeKit/tags)为准。Rust 库和验收工具共用版本号。

## [v1.0.0](https://github.com/Orivelle-Labs/NativeKit/releases/tag/v1.0.0) · 2026-12-26

首个稳定版本，通过 Git 标签 `v1.0.0` 分发。

- **Rust 库**　最低支持 Rust 1.89。默认不启用功能，应用可按需选择 `geometry`、`locking`、`filesystem` 和 `protection`。
- **定位与互斥**　支持锚点定位、工作区约束和像素取整，提供跨进程非阻塞共享锁与独占锁。两项功能均无第三方依赖。
- **文件发布**　在 Windows、macOS 和 Linux 上检查本地目录权限和文件身份，支持同目录暂存与原子发布。默认拒绝覆盖，调用方可显式选择替换。
- **用户数据保护**　通过 Windows DPAPI 保护当前用户的数据，保留系统密文格式。其他平台对有效请求返回 `Unsupported`。
- **独立验收工具**　核对交付文件、SHA-256 和 PE 类型，观察 Windows 窗口与进程退出结果，按构建、文件和必需检查项汇总回执。详见[验收说明](docs/verification.md)。
