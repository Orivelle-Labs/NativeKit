#requires -Version 7.0
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'This test requires Windows' }
. "$PSScriptRoot/../acceptance/windows.ps1"
. "$PSScriptRoot/../acceptance/receipt.ps1"

function Assert-ProbeResult($Result, [string] $Code) {
    $status = if ($Code -eq 'ok') { 'passed' } else { 'failed' }
    if ($Result -isnot [Collections.IDictionary] -or $Result.Count -ne 2 -or
        $Result.status -cne $status -or $Result.code -cne $Code) {
        throw "Expected $status/$Code, got $($Result.status)/$($Result.code)"
    }
    $json = ConvertTo-NativeReceipt -Build 'build.12' -Id 'sample' -Result $Result
    $receipt = $json | ConvertFrom-Json
    if (@($receipt.PSObject.Properties.Name).Count -ne 6 -or
        $receipt.schema -cne 'nativekit.receipt/v1' -or $receipt.kind -cne 'acceptance' -or
        $receipt.build -cne 'build.12' -or $receipt.id -cne 'sample' -or
        $receipt.status -cne $status -or $receipt.code -cne $Code) {
        throw 'Receipt and native result disagree'
    }
}

$bad = @{status = 'passed'; code = 'timeout'; extra = 'never-serialize'}
$json = ConvertTo-NativeReceipt -Build 'ci' -Id 'test' -Result $bad
$receipt = $json | ConvertFrom-Json
if ($json.Contains('never-serialize') -or $receipt.status -cne 'failed' -or
    $receipt.code -cne 'invalid_input') {
    throw 'Invalid receipts must fail closed and omit extra fields'
}

$exe = Join-Path $PSHOME 'pwsh.exe'
$gate = 'Local\NativeKit-' + [Guid]::NewGuid().ToString('N')
$start = [Diagnostics.ProcessStartInfo]::new($exe)
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
$start.RedirectStandardOutput = $true
foreach ($arg in '-NoProfile', '-NonInteractive', '-STA', '-File', "$PSScriptRoot/fixtures/window.ps1", '-Gate', $gate) {
    $start.ArgumentList.Add($arg)
}

$app = $child = $parentTarget = $childTarget = $null
$release = [Threading.EventWaitHandle]::new($false, 'ManualReset', $gate)
try {
    $app = [Diagnostics.Process]::Start($start)
    $ready = $app.StandardOutput.ReadLineAsync()
    if (-not $ready.Wait(30000) -or $ready.Result -notmatch '^[1-9][0-9]*$') {
        throw 'No child process reported by the window fixture'
    }
    # Keep an independent witness for cleanup, even if a probe fails.
    $child = [Diagnostics.Process]::GetProcessById([int] $ready.Result)
    [void] $child.SafeHandle
    $parentTarget = Open-NativeTarget -ProcessId $app.Id -Executable $exe
    $childTarget = Open-NativeTarget -ProcessId $child.Id -Executable $exe

    $rejected = $false
    try {
        $wrong = Open-NativeTarget -ProcessId $app.Id -Executable "$env:SystemRoot\System32\cmd.exe"
    } catch {
        $rejected = $true
    }
    if (-not $rejected) {
        $wrong.Dispose()
        throw 'Accepted a mismatched executable'
    }

    Assert-ProbeResult (Wait-NativeWindow -Target $childTarget -TimeoutMs 300) 'timeout'
    Assert-ProbeResult (Wait-NativeWindow -Target $parentTarget -TimeoutMs 300) 'timeout'
    $app.StandardInput.WriteLine('show')
    $visible = $app.StandardOutput.ReadLineAsync()
    if (-not $visible.Wait(10000) -or $visible.Result -cne 'visible') {
        throw 'The fixture did not show its window'
    }
    Assert-ProbeResult (Wait-NativeWindow -Target $parentTarget -TimeoutMs 400) 'timeout'
    $app.StandardInput.WriteLine('pump')
    Assert-ProbeResult (Wait-NativeWindow -Target $parentTarget -TimeoutMs 1000 -StableSamples 0) 'invalid_input'
    Assert-ProbeResult (Wait-NativeWindow -Target $parentTarget -TimeoutMs 10000 -StableSamples 3) 'ok'

    $app.Refresh()
    if (-not $app.CloseMainWindow() -or -not $app.WaitForExit(10000) -or $app.ExitCode -ne 0) {
        throw 'The window fixture did not exit cleanly'
    }
    Assert-ProbeResult (Wait-NativeWindow -Target $parentTarget -TimeoutMs 1000) 'process_exited'
    $targets = @($parentTarget, $childTarget)
    $pair = @{ Targets = $targets; TimeoutMs = 300 }
    $single = @{ Targets = $childTarget; TimeoutMs = 300 }
    Assert-ProbeResult (Wait-NativeExit -Targets @() -TimeoutMs 300) 'invalid_input'
    Assert-ProbeResult (Wait-NativeExit -Targets $targets -TimeoutMs 300) 'timeout'

    # Neither a matching STILL_ACTIVE value nor the first target's mismatch
    # can produce a verdict while the second target is still alive.
    Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes 259) 'timeout'
    Assert-ProbeResult (Wait-NativeExit @pair -ExpectedExitCodes @(1, 259)) 'timeout'
    Assert-ProbeResult (Wait-NativeExit @pair -ExpectedExitCodes 0) 'invalid_input'
    Assert-ProbeResult (Wait-NativeExit @pair -ExpectedExitCodes @(0, $null)) 'invalid_input'
    Assert-ProbeResult (Wait-NativeExit @pair -ExpectedExitCodes @(0, 259, 0)) 'invalid_input'
    Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes @()) 'invalid_input'
    Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes (,[int[]]@(259))) 'invalid_input'
    Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes ([int[,]]::new(1, 1))) 'invalid_input'
    foreach ($badCode in $null, $false, '259', 259.0, 259.5, [decimal]259, -1, 4294967296L, [uint64]::MaxValue) {
        Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes $badCode) 'invalid_input'
    }

    [void] $release.Set()
    Assert-ProbeResult (Wait-NativeExit -Targets $targets -TimeoutMs 10000 -ExpectedExitCodes @(0, 259)) 'ok'
    Assert-ProbeResult (Wait-NativeExit -Targets $targets -TimeoutMs 10000) 'ok'
    Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes 259) 'ok'
    Assert-ProbeResult (Wait-NativeExit @pair -ExpectedExitCodes ([uint32[]]@(0, 259))) 'ok'
    $reverse = @{ Targets = @($childTarget, $parentTarget); TimeoutMs = 300 }
    Assert-ProbeResult (Wait-NativeExit @reverse -ExpectedExitCodes @([uint64]259, [byte]0)) 'ok'
    Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes 0) 'exit_code_mismatch'
    Assert-ProbeResult (Wait-NativeExit @pair -ExpectedExitCodes @(259, 0)) 'exit_code_mismatch'
    Assert-ProbeResult (Wait-NativeExit @pair -ExpectedExitCodes @(0, 23)) 'exit_code_mismatch'
    Assert-ProbeResult (Wait-NativeExit @single -ExpectedExitCodes ([uint32]::MaxValue)) 'exit_code_mismatch'
} finally {
    [void] $release.Set()
    try {
        if ($app -and -not $app.HasExited) {
            $app.Kill()
            if (-not $app.WaitForExit(5000)) { throw 'Window fixture cleanup timed out' }
        }
        if ($child -and (-not $child.WaitForExit(10000) -or $child.ExitCode -ne 259)) {
            throw 'The child fixture did not return its expected exit code'
        }
    } finally {
        if ($childTarget) { $childTarget.Dispose() }
        if ($parentTarget) { $parentTarget.Dispose() }
        if ($child) { $child.Dispose() }
        if ($app) { $app.Dispose() }
        $release.Dispose()
    }
}
Write-Host 'Verified redacted receipts, executable identity, hidden, busy and responsive windows, and ordered process exit codes.'
