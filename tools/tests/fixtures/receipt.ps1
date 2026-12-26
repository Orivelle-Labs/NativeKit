# Read a real Node artifact receipt. A matching binary alone cannot turn a
# failed window check into a successful one.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/../../acceptance/receipt.ps1"
$files = [Console]::In.ReadToEnd() | ConvertFrom-Json
$params = @{
    Build = 'pr-23.1'
    Id = 'window'
    Result = @{ status = 'failed'; code = 'timeout' }
    Artifacts = $files
    ArtifactId = 'setup'
}
ConvertTo-NativeReceipt @params
$params.Result = @{ status = 'passed'; code = 'ok' }
ConvertTo-NativeReceipt @params
$params.Id = 'shutdown'
ConvertTo-NativeReceipt @params
$params.Result = @{ status = 'failed'; code = 'exit_code_mismatch' }
ConvertTo-NativeReceipt @params

function Assert-Rejected {
    try { $null = ConvertTo-NativeReceipt @params } catch { return }
    throw 'Accepted inconsistent artifact evidence'
}

$params.Build = 'other'
Assert-Rejected
$params.Build = 'pr-23.1'
$params.ArtifactId = 'missing'
Assert-Rejected
$params.ArtifactId = 'setup'
$files.status = 'failed'
Assert-Rejected
$files.status = 'passed'
$files.kind = 'acceptance'
Assert-Rejected
$files.kind = 'artifacts'
$files.files += $files.files[0]
Assert-Rejected
