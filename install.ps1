#requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateNotNullOrEmpty()][string] $From,
    [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string] $Version,
    [switch] $Update
)

$ErrorActionPreference = 'Stop'
if (($env:PROCESSOR_ARCHITEW6432, $env:PROCESSOR_ARCHITECTURE) -notcontains 'AMD64') {
    throw 'Expected x86_64 Windows.'
}
if ($From -match '^http://' -and $From -notmatch '^http://(localhost|127[.]0[.]0[.]1)(:[0-9]+)?(/|$)') {
    throw 'Use HTTPS outside loopback.'
}
$bin = Join-Path $env:LOCALAPPDATA 'Programs\mimux'
$stage = Join-Path $bin ('.install-' + [guid]::NewGuid())
$api = 'https://api.github.com/repos/matheusb432/mimux/releases'
$token = $env:GITHUB_TOKEN

function Get-Download($Name, $Url, $Accept) {
    $options = @('-q', '--globoff', '--fail', '--silent', '--show-error', '--location', '--max-time', '600',
        '--proto', '=https,http', '--proto-redir', '=https', '--output', (Join-Path $stage $Name))
    if ($Accept) {
        "Authorization: Bearer $token" | curl.exe @options --header '@-' --header "Accept: $Accept" $Url
    } else {
        curl.exe @options $Url
    }
    if ($LASTEXITCODE) { throw "Download failed for $Name" }
}

function Get-Asset($Name) {
    if (!$From) {
        $ids = @($release.assets | Where-Object { $_.name -ceq $Name } | ForEach-Object { $_.id })
        if ($ids.Count -ne 1) { throw "Missing or ambiguous asset $Name" }
        Get-Download $Name "$api/assets/$([long]$ids[0])" 'application/octet-stream'
    } elseif ($From -match '^https?://') {
        Get-Download $Name "$($From.TrimEnd('/'))/$Name"
    } else {
        Copy-Item -LiteralPath (Join-Path $From $Name) -Destination $stage
    }
}

function Invoke-Mimux($Command) {
    & (Join-Path $bin 'mimux.exe') $Command
    if ($LASTEXITCODE) { throw "mimux $Command failed" }
}

function Wait-ServerExit {
    # Task Scheduler can acknowledge the stop while the executable is still mapped.
    $path = Join-Path $bin 'mimux-server.exe'
    for ($attempt = 0; ; $attempt++) {
        $running = Get-Process -Name 'mimux-server' -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $path }
        if (!$running) { return }
        if ($attempt -ge 120) { throw "Timed out waiting for $path to exit." }
        Start-Sleep -Milliseconds 250
    }
}

function Remove-InstallPath($Path) {
    for ($attempt = 1; ; $attempt++) {
        try {
            Remove-Item -LiteralPath $Path -Recurse -Force
            return
        } catch [System.UnauthorizedAccessException], [System.IO.IOException] {
            if ($attempt -ge 40) { throw }
            Start-Sleep -Milliseconds 250
        }
    }
}

$installFailed = $false
$keepBackup = $false
$previous = $null
[void][IO.Directory]::CreateDirectory($stage)
try {
    $env:GITHUB_TOKEN = $null
    $official = !$From -and !$token
    if (!$From) {
        if ($token) {
            $tag = if ($Version) { "tags/v$Version" } else { 'latest' }
            Get-Download 'release.json' "$api/$tag" 'application/vnd.github+json'
            $release = Get-Content -Raw -LiteralPath (Join-Path $stage 'release.json') | ConvertFrom-Json
        } else {
            $tag = if ($Version) { "download/v$Version" } else { 'latest/download' }
            $From = "https://github.com/matheusb432/mimux/releases/$tag"
        }
    }
    Get-Asset 'SHA256SUMS'
    $name = $null
    foreach ($line in Get-Content -LiteralPath (Join-Path $stage 'SHA256SUMS')) {
        if ($line -cmatch '^([a-fA-F0-9]{64}) [ *](mimux-([0-9]+\.[0-9]+\.[0-9]+)-x86_64-pc-windows-msvc\.zip)$') {
            if ($Version -and $Version -ne $Matches[3]) { continue }
            if ($name) { throw 'Ambiguous checksums. Select a single release with -Version.' }
            $name = $Matches[2]
            $digest = $Matches[1]
            if ($official) { $From = "https://github.com/matheusb432/mimux/releases/download/v$($Matches[3])" }
        }
    }
    if (!$name) { throw 'Missing checksum for the selected Windows release.' }
    Get-Asset $name
    $archive = Join-Path $stage $name
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $digest) {
        throw "Checksum mismatch for $name"
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $source = Join-Path $stage 'core'
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $source)
    $files = 'mimux.exe', 'mimux-server.exe', 'git-tools.exe', 'gtl.exe', 'pwf.exe', 'pwf-nvim.exe', 'pwf-mcp.exe'
    foreach ($file in $files) {
        if ([IO.Directory]::Exists((Join-Path $bin $file))) { throw "Directory in place of $file" }
        if (![IO.File]::Exists((Join-Path $source $file))) { throw "Missing $file" }
    }
    if ([IO.File]::Exists((Join-Path $bin 'pwf-runtime'))) { throw 'File in place of pwf runtime' }
    if (![IO.Directory]::Exists((Join-Path $source 'pwf-runtime'))) { throw 'Missing pwf runtime' }

    $oldCli = Join-Path $bin '.mimux-previous.exe'
    if ([IO.File]::Exists($oldCli)) { Remove-InstallPath $oldCli }
    $previous = Join-Path $stage 'previous'
    [void][IO.Directory]::CreateDirectory($previous)
    $installed = @()
    if ($Update) { Invoke-Mimux down }
    try {
        if ($Update) { Wait-ServerExit }
        foreach ($file in ($files + 'pwf-runtime')) {
            $dest = Join-Path $bin $file
            $new = Join-Path $source $file
            if ([IO.File]::Exists($dest) -and $file -ne 'mimux.exe') {
                [IO.File]::Replace($new, $dest, (Join-Path $previous $file))
                $installed += $file
            } else {
                # Windows holds the updating CLI open until this script returns.
                if (Test-Path -LiteralPath $dest) { Move-Item -LiteralPath $dest -Destination $previous }
                $installed += $file
                Move-Item -LiteralPath $new -Destination $dest
            }
        }
        Invoke-Mimux setup
    } catch {
        $keepBackup = $true
        Write-Warning "Installation failed. Restoring files from $previous."
        foreach ($file in $installed) {
            $dest = Join-Path $bin $file
            if (Test-Path -LiteralPath $dest) { Remove-InstallPath $dest }
            $backup = Join-Path $previous $file
            if (Test-Path -LiteralPath $backup) { Move-Item -LiteralPath $backup -Destination $dest }
        }
        $keepBackup = $false
        if ($Update) { Invoke-Mimux up }
        throw
    }
    if ($Update) {
        Invoke-Mimux up
    }
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $bin) {
        [Environment]::SetEnvironmentVariable('Path', (@($userPath, $bin) -match '.' -join ';'), 'User')
    }
    if (($env:Path -split ';') -notcontains $bin) { $env:Path += ";$bin" }
    if (!$Update) {
        Write-Host 'Start the server with: mimux up'
        Write-Host 'For phone terminals, check mimux doctor and adjust the UDP port if needed. Administrator PowerShell:'
        Write-Host ('New-NetFirewallRule -DisplayName "Mimux terminals" -Direction Inbound -Program "{0}" -Protocol UDP -LocalPort 7681 -Action Allow -Profile Private' -f (Join-Path $bin 'mimux-server.exe'))
    }
} catch {
    $installFailed = $true
    throw
} finally {
    $env:GITHUB_TOKEN = $token
    if (!$keepBackup) {
        try {
            if ($Update -and $previous -and [IO.File]::Exists((Join-Path $previous 'mimux.exe'))) {
                Move-Item -LiteralPath (Join-Path $previous 'mimux.exe') -Destination $oldCli
            }
            Remove-InstallPath $stage
        } catch {
            if (!$installFailed) { throw }
            Write-Warning "Could not clean up ${stage}: $_"
        }
    }
}
