# A synthetic CurrentUser record must be usable by the creator and rejected
# under a distinct, functional profile on the same disposable Windows VM.
param([string] $ExpectedSid, [string] $Record)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Security
$purpose = [byte[]](0, 127, 255, 3)
$scope = [Security.Cryptography.DataProtectionScope]::CurrentUser
$dpapi = [Security.Cryptography.ProtectedData]

if ($ExpectedSid) {
    if ([Security.Principal.WindowsIdentity]::GetCurrent().User.Value -ne $ExpectedSid) {
        throw 'Unexpected test identity'
    }
    # Do not mistake a missing or unusable profile for a successful denial.
    $probe = $dpapi::Protect([byte[]](5, 6), $purpose, $scope)
    if (($dpapi::Unprotect($probe, $purpose, $scope) -join ',') -ne '5,6') {
        throw 'Second profile control failed'
    }
    $other = [Convert]::FromBase64String($Record)
    try {
        [void] $dpapi::Unprotect($other, $purpose, $scope)
    } catch [Security.Cryptography.CryptographicException] {
        Write-Output 'Verified second profile and denied foreign record'
        exit 0
    }
    throw 'A second local account opened the original record'
}

if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or
    $env:GITHUB_REPOSITORY -ne 'Orivelle-Labs/NativeKit' -or $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch' -or
    $env:NATIVEKIT_USER_FIXTURE -ne 'true' -or $env:GITHUB_ACTIONS -ne 'true') {
    throw 'Requires explicit opt-in on the dedicated GitHub-hosted Windows test job'
}
$sample = Join-Path $env:GITHUB_WORKSPACE 'target\nativekit-scope.bin'
$blob = [IO.File]::ReadAllBytes($sample)
Remove-Item -LiteralPath $sample
$clear = $dpapi::Unprotect($blob, $purpose, $scope)
if ($clear.Length -ne 32 -or ($clear -ne 23).Count) { throw 'Creator control failed' }

$name = 'nk' + [Guid]::NewGuid().ToString('N').Substring(0, 12)
$random = New-Object byte[] 24
$rng = [Security.Cryptography.RandomNumberGenerator]::Create()
try { $rng.GetBytes($random) } finally { $rng.Dispose() }
$password = ConvertTo-SecureString ('Nk!9' + [Convert]::ToBase64String($random)) -AsPlainText -Force
$user = New-LocalUser -Name $name -Password $password -AccountExpires (Get-Date).AddHours(1)
try {
    $group = Get-LocalGroup -SID 'S-1-5-32-545'
    if ($user.SID.Value -notin (Get-LocalGroupMember -Group $group).SID.Value) {
        Add-LocalGroupMember -Group $group -Member $user
    }
    # Leave the environment block unset so Windows builds it from the new
    # profile. A machine-only environment can fail before PowerShell starts.
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = "$PSHOME\powershell.exe"
    $start.Arguments = "-NoProfile -NonInteractive -File `"$PSCommandPath`" -ExpectedSid $($user.SID.Value) -Record $([Convert]::ToBase64String($blob))"
    $start.UserName = $name
    $start.Domain = $env:COMPUTERNAME
    $start.Password = $password
    $start.LoadUserProfile = $true
    $start.WorkingDirectory = $env:SystemRoot
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $child = [Diagnostics.Process]::Start($start)
    try {
        $output = $child.StandardOutput.ReadToEndAsync()
        $errors = $child.StandardError.ReadToEndAsync()
        if (-not $child.WaitForExit(60000)) {
            $child.Kill()
            throw 'Second profile timed out'
        }
        if ($child.ExitCode -ne 0 -or $output.Result.Trim() -ne 'Verified second profile and denied foreign record') {
            throw "Second profile check failed ($($child.ExitCode)). $($errors.Result)"
        }
    } finally {
        $child.Dispose()
    }
} finally {
    Remove-LocalUser -SID $user.SID
    $password.Dispose()
    if (Get-LocalUser | Where-Object SID -eq $user.SID) { throw 'Test account still exists' }
    Write-Host 'Verified temporary account removal.'
}
Write-Host 'Both profiles passed their own controls. Cross-user access was denied. Test account removed.'
