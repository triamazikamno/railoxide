# Runs as the temporary standard user, never as the Actions runner.
param([Parameter(Mandatory)][string]$ExpectedSid, [switch]$InjectFailure)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if ($identity.User.Value -ne $ExpectedSid -or $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Wrong build identity or elevated token'
}
if ($InjectFailure) { exit 37 }

# The runner already verified UDP and direct DNS blocks for this account.
python dev/release/probe.py check-tcp $env:PROBE_CONTROL
$url = [uri]'https://index.crates.io/config.json'
# .NET's Windows proxy always returns false from IsBypassed, even for direct connections.
if ($null -ne [Net.Http.HttpClient]::DefaultProxy.GetProxy($url)) {
    throw '.NET selected a proxy for the crates.io index'
}
if (-not (netsh.exe winhttp show proxy | Select-String -SimpleMatch 'Direct access (no proxy server)')) {
    throw 'Cannot verify direct WinHTTP access'
}
# BITS requires an interactive logon. Reject even an accepted asynchronous job.
function Assert-BitsDenied {
    try {
        $job = Start-BitsTransfer -Asynchronous -Source $url.AbsoluteUri -Destination "$env:TEMP\bits-test"
    } catch {
        $code = '0x{0:X8}' -f $_.Exception.GetBaseException().HResult
        if ($_.FullyQualifiedErrorId -match '^HRESULT (0x[0-9a-f]{8}),') { $code = $Matches[1] }
        # Not logged on, service disabled, or access denied.
        if ($code -notin '0x800704DD','0x80070422','0x80070005') { throw }
        "Standard build user, no system proxy. BITS denied ($code)." >> $env:GITHUB_STEP_SUMMARY
        return
    }
    if ($job) { Remove-BitsTransfer -BitsJob $job }
    throw 'BITS did not reject a transfer from the build account'
}
Assert-BitsDenied

$PSNativeCommandUseErrorActionPreference = $false
python scripts/windows-packaging.py package
exit $LASTEXITCODE
