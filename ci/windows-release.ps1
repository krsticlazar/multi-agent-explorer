#Requires -Version 7.4

[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('\A[0-9a-fA-F]{40}\z')]
    [string]$Commit,

    [ValidateNotNullOrEmpty()]
    [string]$SigningKey = "$env:USERPROFILE\.minisign\max.key"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Commit = $Commit.ToLowerInvariant()

function Invoke-CheckedNative {
    param([string]$Command, [string[]]$Arguments)

    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Command exited with code $LASTEXITCODE."
    }
}

function Assert-ReleaseCheckout {
    $headCommit = Invoke-CheckedNative git @('rev-parse', '--verify', 'HEAD')
    if ($headCommit -ne $Commit) {
        throw "Expected commit $Commit but found $headCommit."
    }
    if (Invoke-CheckedNative git @('--no-optional-locks', 'status', '--porcelain', '--untracked-files=normal')) {
        throw 'Build from a clean checkout, including untracked files.'
    }
}

if (-not $IsWindows) {
    throw 'Run this script on Windows in an x64 Visual Studio developer shell.'
}

$repo = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $repo
$scratch = $null
$stage = $null
try {
    Assert-ReleaseCheckout
    $dist = Join-Path $repo 'target/dist/windows'
    if (Test-Path -LiteralPath $dist) {
        throw "Move the existing $dist directory aside before running this script."
    }
    Get-Command -Name cargo, rustc, dumpbin, minisign -CommandType Application -ErrorAction Stop | Out-Null
    $minisignVersion = & minisign -v 2>&1
    if ($LASTEXITCODE -ne 0 -or "$minisignVersion" -notmatch '^minisign 2\.\d+\.\d+$') {
        throw "MAX requires minisign 2.x for SLH-DSA signing. Found: $minisignVersion"
    }
    $SigningKey = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($SigningKey)

    $versionMatch = [regex]::Match((Get-Content -Raw Cargo.toml), '(?m)^version = "(\d+\.\d+\.\d+)"\r?$')
    if (-not $versionMatch.Success) {
        throw 'Expected a stable version in Cargo.toml.'
    }
    $version = $versionMatch.Groups[1].Value
    $keyMatch = [regex]::Match((Get-Content -Raw src/update/mod.rs), '(?m)^pub const RELEASE_PUBLIC_KEY: &str = "([A-Za-z0-9+/=]+)";\r?$')
    if (-not $keyMatch.Success) {
        throw 'The release commit must contain RELEASE_PUBLIC_KEY.'
    }
    $publicKey = $keyMatch.Groups[1].Value

    Write-Information "Building MAX $version from $Commit" -InformationAction Continue
    Invoke-CheckedNative rustc @('--version')
    $target = 'x86_64-pc-windows-msvc'
    $cargoOptions = @('--locked', '--target', $target, '--target-dir', 'target')
    Invoke-CheckedNative cargo (@('clippy') + $cargoOptions + @('--all-targets', '--', '-D', 'warnings'))
    Invoke-CheckedNative cargo (@('test') + $cargoOptions)
    Invoke-CheckedNative cargo (@('build', '--release') + $cargoOptions)

    $distParent = Split-Path -Parent $dist
    $stage = [IO.Directory]::CreateDirectory((Join-Path $distParent ".windows.$([guid]::NewGuid())")).FullName
    $name = "max-$version-windows-x86_64.exe"
    $exe = Join-Path $stage $name
    Copy-Item -LiteralPath "target/$target/release/max.exe" -Destination $exe
    $productVersion = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    if ($productVersion -cne $version) {
        throw "Expected PE ProductVersion $version but found '$productVersion'."
    }
    $imports = @(Invoke-CheckedNative dumpbin @('/DEPENDENTS', $exe) | Where-Object { $_ -match '^\s*[\w.-]+\.dll\s*$' })
    if (-not $imports) {
        throw 'DUMPBIN found no DLL dependencies. Check the MSVC toolchain and its output.'
    }
    $runtimeImports = $imports | Where-Object { $_ -match '^\s*(vcruntime|msvcp|msvcr|concrt|vccorlib|ucrtbase|api-ms-win-crt)[\w.-]*\.dll\s*$' }
    if ($runtimeImports) {
        throw "The executable imports a dynamic C/C++ runtime DLL: $($runtimeImports -join ', ')."
    }
    Write-Information "PE version $productVersion, no dynamic C/C++ runtime imports." -InformationAction Continue

    $scratch = [IO.Directory]::CreateTempSubdirectory('MAX release ').FullName
    $project = Join-Path $scratch 'Smoke Project'
    $isolatedEnv = @{
        APPDATA = (Join-Path $scratch 'appdata')
        XDG_CONFIG_HOME = (Join-Path $scratch 'config')
        CLAUDE_CONFIG_DIR = (Join-Path $scratch 'claude')
        CODEX_HOME = (Join-Path $scratch 'codex')
    }
    $date = [DateTime]::UtcNow
    $stamp = $date.ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
    $rolloutStamp = $stamp.Replace(':', '-')
    $claudeId = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
    $codexId = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'
    $claudeProject = Join-Path $isolatedEnv.CLAUDE_CONFIG_DIR 'projects/smoke'
    $codexDay = Join-Path $isolatedEnv.CODEX_HOME ('sessions/' + $date.ToString('yyyy/MM/dd', [Globalization.CultureInfo]::InvariantCulture))
    foreach ($path in @($project, $claudeProject, $codexDay) + @($isolatedEnv.Values)) {
        [IO.Directory]::CreateDirectory($path) | Out-Null
    }
    @{ type = 'custom-title'; sessionId = $claudeId; cwd = $project; customTitle = 'Claude smoke'; timestamp = $stamp } |
        ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $claudeProject "$claudeId.jsonl") -Encoding utf8
    @{ type = 'session_meta'; timestamp = $stamp; payload = @{ id = $codexId; cwd = $project; timestamp = $stamp; source = 'cli' } } |
        ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $codexDay "rollout-$rolloutStamp-$codexId.jsonl") -Encoding utf8
    @{ id = $codexId; thread_name = 'Codex smoke'; updated_at = $stamp } |
        ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $isolatedEnv.CODEX_HOME 'session_index.jsonl') -Encoding utf8

    $dump = Join-Path $scratch 'dump.txt'
    $dumpErrors = Join-Path $scratch 'dump-stderr.txt'
    # The release exe has no console. Redirect both streams and wait for its actual exit code.
    $process = Start-Process -FilePath $exe -ArgumentList "--dump `"$project`"" -Environment $isolatedEnv `
        -RedirectStandardOutput $dump -RedirectStandardError $dumpErrors -PassThru
    $null = $process.Handle
    try {
        if (-not $process.WaitForExit(30000)) {
            throw 'MAX --dump did not exit within 30 seconds.'
        }
        $rows = @(Get-Content -LiteralPath $dump)
        if ($process.ExitCode -ne 0 -or $rows.Count -ne 2 -or
            -not ($rows -cmatch "^Claude`t$claudeId`t") -or -not ($rows -cmatch "^Codex`t$codexId`t")) {
            throw "MAX --dump failed (exit $($process.ExitCode)). Expected the two synthetic sessions.`n$($rows -join "`n")`n$(Get-Content -Raw -LiteralPath $dumpErrors)"
        }
        Write-Information 'MAX --dump found the two synthetic sessions.' -InformationAction Continue
    } finally {
        if (-not $process.HasExited) {
            $process.Kill()
            $process.WaitForExit()
        }
        $process.Dispose()
    }

    # --updated skips the startup network check and emits a signal after the first painted frame.
    $startupLog = Join-Path $scratch 'startup.txt'
    $process = Start-Process -FilePath $exe -ArgumentList '--updated' -Environment $isolatedEnv `
        -RedirectStandardOutput $startupLog -PassThru
    $null = $process.Handle
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            if ($process.HasExited) {
                throw "MAX exited before painting the launcher (exit $($process.ExitCode))."
            }
            $painted = (Get-Content -LiteralPath $startupLog) -ccontains 'max-update-started'
            if ($painted) { break }
            Start-Sleep -Milliseconds 200
        } while ($timer.Elapsed.TotalSeconds -lt 30)
        if (-not $painted) {
            throw 'MAX did not report a painted launcher within 30 seconds.'
        }
        Write-Information "MAX painted the launcher. Smoke-test folder: $project" -InformationAction Continue
        if ((Read-Host 'Follow the Windows GUI checks in docs/HANDOFF-WINDOWS.md, close MAX, then type PASS') -cne 'PASS') {
            throw 'The owner did not confirm the GUI checks.'
        }
        if (-not $process.WaitForExit(5000) -or $process.ExitCode -ne 0) {
            throw 'The smoke-test window did not close cleanly.'
        }
    } finally {
        if (-not $process.HasExited) {
            $process.Kill()
            $process.WaitForExit()
        }
        $process.Dispose()
    }

    Assert-ReleaseCheckout
    Push-Location -LiteralPath $stage
    try {
        $sums = 'SHA256SUMS.txt'
        $signature = "$sums.minisig"
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
        [IO.File]::WriteAllText((Join-Path $stage $sums), "$hash *$name`n")
        $comment = "MAX $version Windows x86-64 $Commit"
        Invoke-CheckedNative minisign @('-Sm', $sums, '-s', $SigningKey, '-x', $signature, '-t', $comment)
        $signedComment = Invoke-CheckedNative minisign @('-Vm', $sums, '-H', '-Q', '-P', $publicKey, '-x', $signature)
        if ($signedComment -cne $comment) {
            throw 'Unexpected signed release comment.'
        }
        $verifiedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
        if ((Get-Content -Raw -LiteralPath $sums) -cne "$verifiedHash *$name`n") {
            throw 'The signed checksum manifest does not match the executable.'
        }
    } finally {
        Pop-Location
    }
    [IO.Directory]::Move($stage, $dist)
    $stage = $null
    Write-Information "Verified Windows candidate: $dist" -InformationAction Continue
} finally {
    if ($scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
    if ($stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
    Pop-Location
}
