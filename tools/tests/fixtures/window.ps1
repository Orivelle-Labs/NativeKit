# The child intentionally outlives the form. Its lifetime is bounded even
# if the test runner disappears without releasing the per-run event.
param([Parameter(Mandatory)][string] $Gate, [switch] $Child)

$ErrorActionPreference = 'Stop'
if ($Child) {
    $release = [Threading.EventWaitHandle]::OpenExisting($Gate)
    try {
        if (-not $release.WaitOne(90000)) { throw 'Child release timed out' }
    } finally {
        $release.Dispose()
    }
    # This is a real exit code as well as Windows' STILL_ACTIVE sentinel.
    exit 259
}

Add-Type -AssemblyName System.Windows.Forms
$form = [Windows.Forms.Form]::new()
try {
    $form.Text = 'NativeKit synthetic window'
    $form.StartPosition = [Windows.Forms.FormStartPosition]::CenterScreen
    [void] $form.Handle
    $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $PSHOME 'pwsh.exe'))
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($arg in '-NoProfile', '-NonInteractive', '-STA', '-File', $PSCommandPath, '-Gate', $Gate, '-Child') {
        $start.ArgumentList.Add($arg)
    }
    $childProcess = [Diagnostics.Process]::Start($start)
    try {
        [Console]::WriteLine($childProcess.Id)
    } finally {
        $childProcess.Dispose()
    }

    # The handle exists, but the form must remain hidden until the test asks.
    if ([Console]::ReadLine() -ne 'show') { throw 'Missing show request' }
    # A visible handle alone must not pass when its UI thread is blocked.
    $form.Show()
    [Console]::WriteLine('visible')
    if ([Console]::ReadLine() -ne 'pump') { throw 'Missing pump request' }
    [Windows.Forms.Application]::Run($form)
} finally {
    $form.Dispose()
}
