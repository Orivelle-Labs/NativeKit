# 文件清单验证与 Windows 原生验收

两套工具可以独立运行。文件验证和回执汇总需要 Node.js 22 或更高版本，支持 macOS、Linux 和 Windows。窗口和进程检查需要 Windows 桌面会话及 PowerShell 7。均使用内置模块。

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
- 使用可信父目录下、核对时没有并发改动的本地目录。路径使用 NFC 和 `/`，区分大小写，禁止设备名和 `..`。单个路径最多 32 层、1024 字节。每份规则允许 1 至 4096 个文件。CLI 输入为不超过 8 MiB 的 UTF-8 JSON。
- 为避免跨平台重名，文件和每一级父目录都按 JavaScript 的 `toLowerCase().toUpperCase().normalize('NFC')` 比较。不同路径得到相同结果时拒绝整份清单，例如同一目录下的 `straße` 和 `STRAẞE`。该规则只用于预检冲突，核对磁盘时仍要求实际名称转为 NFC 后与清单精确一致。目标文件系统可能另有限制。
- Node 调用方可直接导入 [`snapshot(directory, plan, build)` 和 `verify(directory, manifest, build)`](../tools/artifacts/manifest.mjs)。前者在失败时抛出带 `code` 的错误，后者始终返回检查回执。两者都是异步函数。

## 观察 Windows 进程

由测试程序启动应用并提供进程 ID、预期的绝对路径和构建标识。以下示例中 `$app`、`$child` 是测试程序启动的两个进程，`$appPath`、`$childPath` 来自预期的安装布局。示例使用上一步核对过的安装包。切换工具版本时请启动新的 `pwsh` 进程，以免复用先前加载的 C# 类型。

每次运行都应使用独立的证据目录或文件名。下例在绑定进程之前分配新的回执路径。即使本次测试在写入第一条回执前失败，也不会读到上一次的结果。

```powershell
$ErrorActionPreference = 'Stop'
$checksPath = Join-Path $PWD ("checks-{0}.jsonl" -f [Guid]::NewGuid().ToString('N'))
. ./tools/acceptance/windows.ps1
. ./tools/acceptance/receipt.ps1

$evidence = @{
    Build = 'build.42'
    Artifacts = Get-Content -LiteralPath ./receipt.json -Raw | ConvertFrom-Json
    ArtifactId = 'setup'
}
$main = $worker = $null
try {
    $main = Open-NativeTarget -ProcessId $app.Id -Executable $appPath
    $worker = Open-NativeTarget -ProcessId $child.Id -Executable $childPath
    $ready = Wait-NativeWindow -Target $main -TimeoutMs 10000 -StableSamples 3
    ConvertTo-NativeReceipt @evidence -Id 'window' -Result $ready |
        Set-Content -LiteralPath $checksPath -Encoding utf8
    if ($ready.status -ne 'passed') { throw 'Window check failed' }

    # 示例应用关闭主窗口即退出。其他应用可换成自己的退出操作。
    if (-not $app.CloseMainWindow()) { throw 'Could not request a normal exit' }
    $exit = Wait-NativeExit -Targets @($main, $worker) -TimeoutMs 10000 -ExpectedExitCodes @(0, 0)
    ConvertTo-NativeReceipt @evidence -Id 'shutdown' -Result $exit |
        Add-Content -LiteralPath $checksPath -Encoding utf8
    if ($exit.status -ne 'passed') { throw 'Exit check failed' }
} finally {
    if ($worker) { $worker.Dispose() }
    if ($main) { $main.Dispose() }
}
```

[进程目标](../tools/acceptance/windows.ps1)按 PID 和路径核对并持有句柄。绑定失败会抛出异常。`Dispose()` 只释放句柄。工具不启动或终止目标，不模拟鼠标操作，也不自动追踪后代。

- `Wait-NativeWindow` 要求同一顶层窗口连续通过采样，默认两次。窗口需与显示器相交、未隐藏或最小化，并在时限内响应 `WM_NULL`。检查不读取窗口标题或内容。产品仍需自行确认页面、托盘操作和业务状态。
- `Wait-NativeExit` 共用一个超时预算。省略 `-ExpectedExitCodes` 时只等待所有显式目标退出。传入时，每个目标按顺序对应一个 0 至 4294967295 的整数。单个目标可直接传 `-ExpectedExitCodes 23` 来验证预期失败。参数个数或类型不符返回 `invalid_input`。
- 全部目标退出后才通过原进程句柄核对退出码。超时返回 `timeout`，读取失败返回 `probe_failed`，退出码不符返回 `exit_code_mismatch`。结果只含状态和错误标识。未传入的子进程及服务清理由调用方核对。

## 读取回执

两套工具共用 `nativekit.receipt/v1`。先核对 `schema`、`kind` 和 `build`，再要求 `status` 为 `passed` 且 `code` 为 `ok`。缺少回执或指定检查项时，验收未完成。

| `kind` | 回执内容 | 常见失败码 |
| --- | --- | --- |
| `artifacts` | 成功时返回 `files`，逐项记录 ID、长度、摘要和已核对的 PE 信息。失败时可包含对应的 `id` | `build_mismatch`、`inventory_mismatch`、`unsafe_entry`、`role_mismatch`、`digest_mismatch` |
| `acceptance` | [回执函数](../tools/acceptance/receipt.ps1)每次输出一行 JSON，记录检查项 `id` 与结果 | `timeout`、`process_exited`、`probe_failed`、`exit_code_mismatch`、`invalid_input` |
| `summary` | 成功时返回构建、文件 ID、摘要及声明的检查项列表。失败时不输出部分结果 | `build_mismatch`、`artifact_mismatch`、`digest_mismatch`、`checks_mismatch`、`check_failed` |

构建、文件和检查项 ID 使用 1 至 128 个 ASCII 字母、数字、点、下划线、加号或连字符，首字符为字母或数字。只填公开标识。回执不含文件路径、进程参数或窗口正文。

单独观察进程时可用 `ConvertTo-NativeReceipt -Build 'build.42' -Id 'window' -Result $ready`。上例额外传入 `Artifacts` 和 `ArtifactId`，要求同一构建的文件验证通过，并且只匹配一个文件 ID。结果附带 `artifactId` 和 `artifactSha256`，检查失败仍会生成失败回执。

## 核对同一个文件的多项检查

从测试计划给出构建标识、文件 ID 和全部必需检查项。保留可信的文件验证回执作为摘要基准。在上一步成功后，使用同一次运行的 `$checksPath`。以下命令要求 `window` 和 `shutdown` 各通过一次。

```powershell
node tools/acceptance/cli.mjs build.42 setup receipt.json $checksPath window shutdown
if ($LASTEXITCODE -ne 0) { throw 'Receipt verification failed' }
```

- [汇总工具](../tools/acceptance/cli.mjs)输出一条 JSON，成功退出码为 0，失败为 1。输入使用工具生成的 UTF-8 JSON，每个文件最多 8 MiB。JSONL 文件每行一条已关联文件的回执，共 1 至 4096 条。保留原始字符串和整数写法，重复键、空行或无效编码会失败。
- 检查项可乱序到达。缺失、重复、多余、失败、未关联文件，或构建、文件 ID、SHA-256 任一不一致都会失败。不同阶段重复执行的检查使用不同 ID，例如 `before.reopen` 和 `after.reopen`。每个文件分别汇总。
- Node 调用方可直接使用 [`verifyReceipts({ build, artifactId, checks }, artifacts, observations)`](../tools/acceptance/receipts.mjs)。`checks` 是预先指定的 ID 数组，`artifacts` 是文件验证回执，`observations` 是单项回执对象数组。

调用方负责保证回执来源可信，使用本次运行的证据，并记录实际使用该文件的过程。汇总只核对回执的一致性，无法单独证明安装、验签或检查的执行顺序。

运行文件验证测试可用 `node --test tools/tests/*.test.mjs`，Windows 上的跨工具测试还需要 PowerShell 7。运行 `pwsh -NoProfile -NonInteractive -File ./tools/tests/windows.test.ps1` 可验证[独立窗口和子进程样例](../tools/tests/windows.test.ps1)。
