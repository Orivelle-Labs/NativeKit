#requires -Version 7.0
# Dot-source this file. Dispose each target in a finally block after all waits.
if ($IsWindows -and -not ('NativeKit.Acceptance.NativeTarget' -as [type])) {
    Add-Type -LiteralPath (Join-Path $PSScriptRoot 'WindowsProbe.cs') -ErrorAction Stop
}

function Open-NativeTarget {
    param($ProcessId, $Executable)

    $failure = 'Could not open or verify the target process.'
    if (-not $IsWindows -or $ProcessId -isnot [int] -or $ProcessId -lt 1 -or
        $Executable -isnot [string]) {
        throw $failure
    }
    try {
        return [NativeKit.Acceptance.NativeTarget]::Open($ProcessId, $Executable)
    } catch {
        throw $failure
    }
}

function Wait-NativeWindow {
    param($Target, $TimeoutMs, $StableSamples = 2)

    if (-not $IsWindows -or $Target -isnot [NativeKit.Acceptance.NativeTarget] -or
        $TimeoutMs -isnot [int] -or $StableSamples -isnot [int]) {
        return @{ status = 'failed'; code = 'invalid_input' }
    }
    try {
        $code = $Target.WaitWindow($TimeoutMs, $StableSamples)
    } catch {
        $code = 'probe_failed'
    }
    if ($code -eq 'ok') { return @{ status = 'passed'; code = 'ok' } }
    return @{ status = 'failed'; code = $code }
}

function Wait-NativeExit {
    param([object[]]$Targets, $TimeoutMs, $ExpectedExitCodes)

    if (-not $IsWindows -or $null -eq $Targets -or $Targets.Length -eq 0 -or
        $TimeoutMs -isnot [int]) {
        return @{ status = 'failed'; code = 'invalid_input' }
    }
    foreach ($target in $Targets) {
        if ($target -isnot [NativeKit.Acceptance.NativeTarget]) {
            return @{ status = 'failed'; code = 'invalid_input' }
        }
    }

    # Validate before binding a typed array. PowerShell otherwise converts
    # nulls, strings and fractional values to integers without rejecting them.
    $expected = $null
    if ($PSBoundParameters.ContainsKey('ExpectedExitCodes')) {
        if ($ExpectedExitCodes -isnot [array]) { $ExpectedExitCodes = ,$ExpectedExitCodes }
        if ($ExpectedExitCodes.Rank -ne 1 -or $ExpectedExitCodes.Length -ne $Targets.Length) {
            return @{ status = 'failed'; code = 'invalid_input' }
        }
        $expected = [uint32[]]::new($Targets.Length)
        $index = 0
        foreach ($value in $ExpectedExitCodes) {
            if (($value -isnot [byte] -and $value -isnot [sbyte] -and
                 $value -isnot [int16] -and $value -isnot [uint16] -and
                 $value -isnot [int32] -and $value -isnot [uint32] -and
                 $value -isnot [int64] -and $value -isnot [uint64]) -or
                [decimal]$value -lt 0 -or [decimal]$value -gt [uint32]::MaxValue) {
                return @{ status = 'failed'; code = 'invalid_input' }
            }
            $expected[$index] = [uint32]$value
            $index++
        }
    }
    try {
        $instances = [NativeKit.Acceptance.NativeTarget[]]$Targets
        $code = [NativeKit.Acceptance.NativeTarget]::WaitExit($instances, $TimeoutMs, $expected)
    } catch {
        $code = 'probe_failed'
    }
    if ($code -eq 'ok') { return @{ status = 'passed'; code = 'ok' } }
    return @{ status = 'failed'; code = $code }
}
