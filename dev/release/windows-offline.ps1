# Non-publishing trial on a disposable windows-2022 runner, after VsDevCmd and preparation.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_EVENT_NAME -notin 'pull_request','workflow_dispatch') {
    throw 'Windows isolation trials require a non-publishing hosted job'
}

$sha = git rev-parse HEAD
if ($sha -cnotmatch '^[0-9a-f]{40}$') { throw 'Cannot identify checkout' }
$rustBin = Split-Path (rustup which --toolchain $env:CARGO_TOOLCHAIN cargo)
$pythonBin = Split-Path (Get-Command python.exe).Source
$wasmBin = Split-Path (Get-Command wasm-bindgen.exe).Source
$control = "$env:RUNNER_TEMP\control.json"
$target = 'x86_64-pc-windows-msvc'

function Assert-BlockRule($name, $sddl) {
    $profiles = @(Get-NetFirewallProfile -PolicyStore ActiveStore)
    if ($profiles.Count -ne 3 -or ($profiles | Where-Object Enabled -ne 'True')) {
        throw 'Firewall is not enabled on all profiles'
    }
    $rule = Get-NetFirewallRule -Name $name -PolicyStore ActiveStore
    $expected = @{ Enabled='True'; Profile='Any'; Action='Block'; Direction='Outbound'; PrimaryStatus='OK' }
    foreach ($key in $expected.Keys) {
        if ($rule.$key -ne $expected[$key]) { throw "Unexpected active firewall rule property $key" }
    }
    if (($rule | Get-NetFirewallSecurityFilter).LocalUser -ne $sddl) {
        throw 'Outbound rule is not scoped to the build SID'
    }
}

function New-BuildStartInfo($user, $password, $scratch) {
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.WorkingDirectory = $PWD.Path
    $start.UserName = $user.Name
    $start.Domain = $env:COMPUTERNAME
    $start.Password = $password
    $start.UseShellExecute = $false

    # Pass only system and developer tools, with the pinned binaries ahead of rustup proxies.
    $vars = $start.Environment
    $vars.Clear()
    foreach ($key in @('SystemRoot','windir','ComSpec','PATHEXT','ProgramFiles','ProgramFiles(x86)',
            'ProgramData','PROCESSOR_ARCHITECTURE','NUMBER_OF_PROCESSORS','CARGO_HOME',
            'INCLUDE','LIB','LIBPATH','VSINSTALLDIR','VCINSTALLDIR','VCToolsInstallDir',
            'WindowsSdkDir','WindowsSDKVersion','VSCMD_ARG_TGT_ARCH','VSCMD_ARG_HOST_ARCH')) {
        $vars[$key] = [Environment]::GetEnvironmentVariable($key)
    }
    $vars['PATH'] = "$rustBin;$pythonBin;$wasmBin;$env:PATH"
    foreach ($key in 'USERPROFILE','TEMP','TMP','APPDATA','LOCALAPPDATA') { $vars[$key] = $scratch }
    $vars['GITHUB_STEP_SUMMARY'] = "$scratch\summary.md"
    $vars['RAILOXIDE_BUILD_GIT_SHORT_HASH'] = $sha.Substring(0,7)
    $vars['CARGO_NET_OFFLINE'] = 'true'
    $vars['PROBE_CONTROL'] = $control
    $start.RedirectStandardOutput = $true
    return $start
}

function Get-BlockEvents($after) {
    $query = "*[System[Provider[@Name='Microsoft-Windows-Security-Auditing'] and (EventID=5152 or EventID=5157) and EventRecordID > $after]]"
    try {
        Get-WinEvent -LogName Security -FilterXPath $query -ErrorAction Stop
    } catch {
        if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound,*') { throw }
    }
}

function Get-BlockedDestination($event, $processId) {
    # Packet drops (5152) use ProcessId and blocked connections (5157) use ProcessID.
    $fields = @{}
    foreach ($node in ([xml]$event.ToXml()).Event.EventData.Data) {
        $fields[$node.GetAttribute('Name')] = $node.InnerText
    }
    if ([long]$fields.ProcessID -ne $processId) { return }
    Write-Host "WFP $($event.Id) for PID $processId, direction $($fields.Direction), protocol $($fields.Protocol), port $($fields.DestPort)"
    if ($fields.Protocol -eq '17' -and $fields.Direction -eq '%%14593') {
        return [Net.IPEndPoint]::new([ipaddress]$fields.DestAddress, [int]$fields.DestPort)
    }
}

function Wait-DatagramBlocks($probe, $after) {
    $pending = $probe.Endpoints
    $seen = 0
    for ($i = 0; $i -lt 10; $i++) {
        foreach ($event in Get-BlockEvents $after) {
            $seen++
            $after = [Math]::Max($after, $event.RecordId)
            $destination = Get-BlockedDestination $event $probe.ProcessId
            if ($pending.Remove($destination)) {
                "WFP $($event.Id) confirmed outbound UDP block for PID $($probe.ProcessId) to $destination." >> $env:GITHUB_STEP_SUMMARY
            }
        }
        if ($pending.Count -eq 0) { return }
        Start-Sleep -Milliseconds 500
    }
    throw "Read $seen WFP block events. Missing outbound UDP block for PID $($probe.ProcessId) to $($pending -join ', ')"
}

function ConvertFrom-ProbeOutput($json) {
    $endpoints = [Collections.Generic.HashSet[Net.IPEndPoint]]::new()
    foreach ($endpoint in (ConvertFrom-Json -InputObject $json -NoEnumerate)) {
        [void]$endpoints.Add([Net.IPEndPoint]::new([ipaddress]$endpoint[0], [int]$endpoint[1]))
    }
    $controls = Get-Content -Raw -LiteralPath $control | ConvertFrom-Json -AsHashtable
    $reachable = @($controls.Values | Where-Object { $_ })
    if ($endpoints.Count -ne 2 * $reachable.Count) { throw 'Missing UDP or DNS probes' }
    return ,$endpoints
}

function Invoke-DatagramProbe($start) {
    $start.FileName = "$pythonBin\python.exe"
    $start.Arguments = "dev\release\probe.py child windows-datagrams `"$control`""
    $probe = [Diagnostics.Process]::Start($start)
    $output = $probe.StandardOutput.ReadToEndAsync()
    if (-not $probe.WaitForExit(10000)) { throw 'UDP probe timed out' }
    if ($probe.ExitCode -ne 0) { throw "UDP probe exited $($probe.ExitCode)" }
    return @{ ProcessId=$probe.Id; Endpoints=ConvertFrom-ProbeOutput $output.Result }
}

function Test-FailureAudit($category) {
    $policy = auditpol.exe /get "/subcategory:$category" /r | ConvertFrom-Csv
    $setting = $policy.'Inclusion Setting'
    if ($setting -notin 'No Auditing','Success','Failure','Success and Failure') {
        throw "Cannot read audit policy for $category"
    }
    return $setting -in 'Failure','Success and Failure'
}

function Set-FailureAudit($category, $state) {
    auditpol.exe /set "/subcategory:$category" "/failure:$state" | Out-Host
    if ((Test-FailureAudit $category) -ne ($state -eq 'enable')) {
        throw "Cannot $state failure auditing for $category"
    }
}

function Assert-DatagramBlocks($user, $password, $scratch) {
    $start = New-BuildStartInfo $user $password $scratch
    # WFP reports system audit events. Change only missing failure flags for the probe.
    $changed = @()
    try {
        foreach ($category in 'Filtering Platform Connection','Filtering Platform Packet Drop') {
            if (Test-FailureAudit $category) { continue }
            $changed += $category
            Set-FailureAudit $category enable
        }
        $after = (Get-WinEvent -LogName Security -MaxEvents 1 -ErrorAction Stop).RecordId
        $probe = Invoke-DatagramProbe $start
        Wait-DatagramBlocks $probe $after
    } finally {
        foreach ($category in $changed) { Set-FailureAudit $category disable }
    }
}

function Invoke-BuildChild($user, $password, $scratch, $injectFailure) {
    $start = New-BuildStartInfo $user $password $scratch
    $start.FileName = "$PSHOME\pwsh.exe"
    $start.Arguments = "-NoProfile -NonInteractive -File dev\release\windows-build.ps1 -ExpectedSid $($user.SID)"
    if ($injectFailure) { $start.Arguments += ' -InjectFailure' }
    $start.RedirectStandardError = $true
    $child = [Diagnostics.Process]::Start($start)
    $stdout = $child.StandardOutput.BaseStream.CopyToAsync([Console]::OpenStandardOutput())
    $stderr = $child.StandardError.BaseStream.CopyToAsync([Console]::OpenStandardError())
    $volume = [IO.DriveInfo]::new($PWD.Drive.Root)
    $leastFree = $volume.AvailableFreeSpace
    while (-not $child.WaitForExit(15000)) {
        $leastFree = [Math]::Min($leastFree, $volume.AvailableFreeSpace)
    }
    if (-not $injectFailure) {
        "Lowest sampled free space on the checkout volume (15 s interval) was $leastFree bytes." >> $env:GITHUB_STEP_SUMMARY
    }
    if (-not [Threading.Tasks.Task]::WaitAll(@($stdout, $stderr), 10000)) {
        throw 'A descendant kept the build log open after the package command exited'
    }
    return $child.ExitCode
}

function Grant-BuildAccess($grants, $sid) {
    foreach ($path in $grants.Keys) {
        $inherit = if (Test-Path -LiteralPath $path -PathType Container) { '(OI)(CI)' } else { '' }
        icacls.exe $path /grant "*${sid}:$inherit$($grants[$path])" | Out-Null
    }
}

function Remove-Trial($user, $rule, $grants, $scratch) {
    $name = $user.Name
    $sid = $user.SID.Value
    Disable-LocalUser -SID $user.SID
    # Never withdraw the rule while a process could still use the build token.
    $account = "$env:COMPUTERNAME\$name"
    Get-Process -IncludeUserName | Where-Object UserName -eq $account | Stop-Process -Force -ErrorAction SilentlyContinue
    if (Get-Process -IncludeUserName | Where-Object UserName -eq $account) {
        throw 'Build process survived cleanup. Leaving firewall rule in place.'
    }
    if ($rule) { Remove-NetFirewallRule -Name $name }
    try {
        # icacls needs the SID to resolve even when removing numeric grants.
        foreach ($path in $grants.Keys) { icacls.exe $path /remove:g "*$sid" | Out-Null }
    } finally {
        Remove-LocalUser -SID $user.SID
        if (Test-Path "$scratch\summary.md") {
            Get-Content -LiteralPath "$scratch\summary.md" >> $env:GITHUB_STEP_SUMMARY
        }
        if (Test-Path $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
    }
}

function Invoke-IsolatedTrial([switch]$InjectFailure) {
    $name = 'offline-' + [guid]::NewGuid().ToString('N').Substring(0,10)
    $scratch = "$env:RUNNER_TEMP\$name"
    $password = ConvertTo-SecureString ("aB9!" + [guid]::NewGuid().ToString('N')) -AsPlainText -Force
    $user = New-LocalUser -Name $name -Password $password
    $sid = $user.SID.Value
    $sddl = "D:(A;;CC;;;$sid)"
    $grants = @{}
    try {
        Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $user  # Built-in Users
        $rule = New-NetFirewallRule -Name $name -DisplayName $name -Direction Outbound `
            -Action Block -Profile Any -Enabled True -LocalUser $sddl
        Assert-BlockRule $name $sddl
        New-Item -ItemType Directory -Path $scratch | Out-Null
        $grants[$scratch] = 'M'
        $grants[$PWD.Path] = 'RX'
        if (-not $InjectFailure) {
            # A successful control also proves that the runner remains online with the rule in place.
            python dev/release/probe.py control $control $target | Out-Host
            $grants[$control] = 'R'
            $grants[(Split-Path $rustBin)] = 'RX'
            $grants[$wasmBin] = 'RX'
            # The installer moves this file from a private temporary directory, so it can retain that ACL.
            $grants[(Join-Path $wasmBin 'wasm-bindgen.exe')] = 'RX'
            $grants[$pythonBin] = 'RX'
            $grants[(Get-Item -LiteralPath $env:CARGO_HOME).FullName] = 'M'
            $grants[(New-Item -ItemType Directory -Path target -Force).FullName] = 'M'
        }
        Grant-BuildAccess $grants $sid
        if (-not $InjectFailure) { Assert-DatagramBlocks $user $password $scratch }
        $status = Invoke-BuildChild $user $password $scratch $InjectFailure
        Write-Host "Build child exited $status (injected failure: $InjectFailure)"
        Assert-BlockRule $name $sddl
        return $status
    } finally {
        Remove-Trial $user $rule $grants $scratch
    }
}

$initialFree = (Get-PSDrive -Name $PWD.Drive.Name).Free
if ((Invoke-IsolatedTrial -InjectFailure) -ne 37) { throw 'Injected failure did not propagate' }
'Windows SID rule and user cleanup passed after injected exit 37.' >> $env:GITHUB_STEP_SUMMARY
$status = Invoke-IsolatedTrial
$free = (Get-PSDrive -Name $PWD.Drive.Name).Free
"Windows packaging exited $status. Free checkout volume bytes before $initialFree, after $free." >> $env:GITHUB_STEP_SUMMARY
if ($status -ne 0) { exit $status }
$output = @(Get-Item -Path "target\$target\release\build\wallet\*\run\stdout")
$expected = "cargo::rustc-env=RAILOXIDE_GIT_SHORT_HASH=$($sha.Substring(0,7))"
if ($output.Count -ne 1 -or (Get-Content -LiteralPath $output[0].FullName) -cnotcontains $expected) {
    throw 'Wallet build script did not emit the checkout SHA prefix'
}
