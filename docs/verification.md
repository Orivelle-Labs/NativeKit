# 文件清单验证与 Windows 原生验收

两套工具可以独立运行。文件验证需要 Node.js 22 或更高版本，支持 macOS、Linux 和 Windows。窗口和进程检查需要 Windows 桌面会话及 PowerShell 7。均使用内置模块。

## 核对交付目录

用 [CLI](../tools/artifacts/cli.mjs) 为可信的构建目录生成清单，再用清单核对另一个目录。输入可以是提取后的安装文件，也可以是安装器文件所在的专用目录。工具只读文件，解包、代码签名和安装由调用方完成。

例如，将以下规则保存为 `plan.json`。每个文件都有独立角色，允许 32 位安装器交付 64 位应用。普通资源省略 `pe`。

```json
{
  "schema": "nativekit.plan/v1",
  "files": [
    { "id": "setup", "path": "setup.exe", "pe": { "machine": "x86", "subsystem": "gui" } },
    { "id": "app", "path": "bin/Example.exe", "pe": { "machine": "x64", "subsystem": "gui" } },
    { "id": "worker", "path": "bin/helper.exe", "pe": { "machine": "x64", "subsystem": "console" } },
    { "id": "notice", "path": "NOTICE" }
  ]
}
```

在仓库根目录运行。将 `build.42` 换成这次构建的公开标识，例如完整提交号。`staged` 和 `delivered` 应各自只包含上面列出的文件。输入规则、清单和回执存放在两个目录之外。

```sh
node tools/artifacts/cli.mjs snapshot build.42 staged plan.json > manifest.json
node tools/artifacts/cli.mjs verify build.42 delivered manifest.json > receipt.json
```

每条命令成功返回 0，失败返回 1 并输出失败回执。先检查生成清单的退出码。保留可信的 `nativekit.manifest/v1` 原件，避免用待检文件重新生成基准。SHA-256 只说明内容是否与该基准一致，签名有效性需要独立验证。

- 清单包含相对路径、字节数、SHA-256 及声明的 PE 信息。校验要求构建标识和目录内容一致。缺件、多余文件或目录、链接、同名冲突、字节变化都将失败。打包器若修改了文件，调用方需先验证并准备预期的最终字节。
- [PE 检查](../tools/artifacts/pe.mjs)按文件读取有限的头部字段，识别 `x86`、`x64`、`arm64` 和 `gui`、`console`，核对 PE32 或 PE32+ 格式。它不执行文件，也不保证系统能加载文件。
- 使用可信父目录下、核对时没有并发改动的本地目录。路径使用 NFC 和 `/`，区分大小写，禁止仅大小写不同的名称、设备名和 `..`。单个路径最多 32 层、1024 字节。每份规则允许 1 至 4096 个文件。CLI 输入为不超过 8 MiB 的 UTF-8 JSON。
- Node 调用方可直接导入 [`snapshot(directory, plan, build)` 和 `verify(directory, manifest, build)`](../tools/artifacts/manifest.mjs)。前者在失败时抛出带 `code` 的错误，后者始终返回检查回执。两者都是异步函数。

## 观察 Windows 进程

由测试程序启动应用并提供进程 ID、预期的绝对路径和构建标识。以下示例中 `$app`、`$child` 是测试程序启动的两个进程，`$appPath`、`$childPath` 来自预期的安装布局。先绑定实例，再由测试程序按自己的方式请求应用退出。

```powershell
. ./tools/acceptance/windows.ps1
. ./tools/acceptance/receipt.ps1

$main = $worker = $null
try {
    $main = Open-NativeTarget -ProcessId $app.Id -Executable $appPath
    $worker = Open-NativeTarget -ProcessId $child.Id -Executable $childPath
    $ready = Wait-NativeWindow -Target $main -TimeoutMs 10000 -StableSamples 3
    ConvertTo-NativeReceipt -Build 'build.42' -Id 'window' -Result $ready
    if ($ready.status -ne 'passed') { throw 'Window check failed' }

    # 示例应用关闭主窗口即退出。其他应用可换成自己的退出操作。
    if (-not $app.CloseMainWindow()) { throw 'Could not request a normal exit' }
    $exit = Wait-NativeExit -Targets @($main, $worker) -TimeoutMs 10000
    ConvertTo-NativeReceipt -Build 'build.42' -Id 'shutdown' -Result $exit
    if ($exit.status -ne 'passed') { throw 'Exit check failed' }
} finally {
    if ($worker) { $worker.Dispose() }
    if ($main) { $main.Dispose() }
}
```

[进程目标](../tools/acceptance/windows.ps1)按 PID 和路径核对并持有句柄。绑定失败会抛出异常。`Dispose()` 只释放句柄。工具不启动或终止目标，不模拟鼠标操作，也不自动追踪后代。

- `Wait-NativeWindow` 要求同一顶层窗口连续通过采样，默认两次。窗口需与显示器相交、未隐藏或最小化，并在时限内响应 `WM_NULL`。检查不读取窗口标题或内容。产品仍需自行确认页面、托盘操作和业务状态。
- `Wait-NativeExit` 在同一超时预算内等待所有显式目标退出。退出码、未传入的子进程及服务清理需要分别核对。

## 读取回执

两套工具共用 `nativekit.receipt/v1`。先核对 `schema`、`kind` 和 `build`，再要求 `status` 为 `passed` 且 `code` 为 `ok`。缺少回执或指定检查项时，验收未完成。

| `kind` | 回执内容 | 常见失败码 |
| --- | --- | --- |
| `artifacts` | 成功时返回 `files`，逐项记录 ID、长度、摘要和已核对的 PE 信息。失败时可包含对应的 `id` | `build_mismatch`、`inventory_mismatch`、`unsafe_entry`、`role_mismatch`、`digest_mismatch` |
| `acceptance` | [回执函数](../tools/acceptance/receipt.ps1)每次输出一行 JSON，记录检查项 `id` 与结果 | `timeout`、`process_exited`、`probe_failed`、`invalid_input` |

构建、文件和检查项 ID 使用 1 至 128 个 ASCII 字母、数字、点、下划线、加号或连字符，首字符为字母或数字。只填公开标识。回执不含文件路径、进程参数或窗口正文。

要关联上面的安装包，将窗口示例中的第一条 `ConvertTo-NativeReceipt` 调用替换为以下两行。

```powershell
$verified = Get-Content -LiteralPath ./receipt.json -Raw | ConvertFrom-Json
ConvertTo-NativeReceipt -Build 'build.42' -Id 'window' -Result $ready -Artifacts $verified -ArtifactId 'setup'
```

关联要求同一构建的文件验证通过，并且只匹配一个文件 ID。结果附带 `artifactId` 和 `artifactSha256`。窗口检查失败仍会生成失败回执。调用方负责保证回执来源可信，并记录实际使用该安装包的过程。仅关联摘要无法证明已经安装或验签。

运行文件验证测试可用 `node --test tools/tests/*.test.mjs`，Windows 上的跨工具测试还需要 PowerShell 7。运行 `pwsh -NoProfile -NonInteractive -File ./tools/tests/windows.test.ps1` 可验证[独立窗口和子进程样例](../tools/tests/windows.test.ps1)。
