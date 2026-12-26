#requires -Version 7.0
# A receipt records one observation. Its identifiers and optional digest are
# public build metadata supplied by the caller. Never serialize the process.
function ConvertTo-NativeReceipt {
    param($Build, $Id, $Result, $ArtifactSha256)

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
    if ($PSBoundParameters.ContainsKey('ArtifactSha256')) {
        if ($ArtifactSha256 -isnot [string] -or $ArtifactSha256 -cnotmatch '\A[0-9a-f]{64}\z') {
            throw 'Expected a lowercase SHA-256 digest.'
        }
        $receipt.artifactSha256 = $ArtifactSha256
    }
    if ($Result -is [Collections.IDictionary] -and
        $Result['status'] -is [string] -and $Result['code'] -is [string]) {
        if ($Result['status'] -ceq 'passed' -and $Result['code'] -ceq 'ok') {
            $receipt.status = 'passed'
            $receipt.code = 'ok'
        } elseif ($Result['status'] -ceq 'failed' -and
            $Result['code'] -cin 'timeout', 'process_exited', 'probe_failed', 'invalid_input') {
            $receipt.code = $Result['code']
        }
    }
    return ($receipt | ConvertTo-Json -Depth 3 -Compress)
}
