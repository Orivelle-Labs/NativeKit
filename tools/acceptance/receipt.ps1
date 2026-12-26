#requires -Version 7.0
# A receipt records one observation. Bind it to a verified artifact only when
# the build and selected file agree. Never serialize the process or input paths.
function ConvertTo-NativeReceipt {
    param($Build, $Id, $Result, $Artifacts, $ArtifactId)

    $token = '\A[A-Za-z0-9][A-Za-z0-9._+-]{0,127}\z'
    if ($Build -isnot [string] -or $Build -cnotmatch $token -or
        $Id -isnot [string] -or $Id -cnotmatch $token) {
        throw 'Expected public build and check identifiers.'
    }
    $receipt = [ordered]@{
        schema = 'nativekit.receipt/v1'
        kind = 'acceptance'
        build = $Build
        id = $Id
        status = 'failed'
        code = 'invalid_input'
    }
    if ($PSBoundParameters.ContainsKey('Artifacts') -or $PSBoundParameters.ContainsKey('ArtifactId')) {
        if ($ArtifactId -isnot [string] -or $ArtifactId -cnotmatch $token -or
            $null -eq $Artifacts -or $Artifacts.schema -isnot [string] -or
            $Artifacts.schema -cne 'nativekit.receipt/v1' -or
            $Artifacts.kind -isnot [string] -or $Artifacts.kind -cne 'artifacts' -or
            $Artifacts.build -isnot [string] -or $Artifacts.build -cne $Build -or
            $Artifacts.status -isnot [string] -or $Artifacts.status -cne 'passed' -or
            $Artifacts.code -isnot [string] -or $Artifacts.code -cne 'ok' -or
            $Artifacts.files -isnot [array]) {
            throw 'Expected a successful artifact receipt for this build.'
        }
        $chosen = @($Artifacts.files | Where-Object { $_.id -is [string] -and $_.id -ceq $ArtifactId })
        if ($chosen.Count -ne 1 -or $chosen[0].sha256 -isnot [string] -or
            $chosen[0].sha256 -cnotmatch '\A[0-9a-f]{64}\z') {
            throw 'Expected a unique verified file with a SHA-256 digest.'
        }
        $receipt.artifactId = $ArtifactId
        $receipt.artifactSha256 = $chosen[0].sha256
    }
    if ($Result -is [Collections.IDictionary] -and
        $Result['status'] -is [string] -and $Result['code'] -is [string]) {
        if ($Result['status'] -ceq 'passed' -and $Result['code'] -ceq 'ok') {
            $receipt.status = 'passed'
            $receipt.code = 'ok'
        } elseif ($Result['status'] -ceq 'failed' -and
            $Result['code'] -cin 'timeout', 'process_exited', 'probe_failed', 'invalid_input', 'exit_code_mismatch') {
            $receipt.code = $Result['code']
        }
    }
    return ($receipt | ConvertTo-Json -Depth 3 -Compress)
}
