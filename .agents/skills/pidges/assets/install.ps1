# Installs the pidges binary and optionally registers it with local agents.
#
# Default: build, copy the binary, create the store, and print verification.
# Opt in to configuration changes:
#   .\install.ps1 -RegisterClaude -RegisterOpenCode -RegisterAntigravity -InstallSkill

[CmdletBinding()]
param(
    [string]$RepoRoot = '',
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\pidges'),
    [string]$Store = (Join-Path $env:LOCALAPPDATA 'pidges'),
    [switch]$RegisterClaude,
    [switch]$RegisterOpenCode,
    [switch]$RegisterAntigravity,
    [switch]$InstallSkill
)

$ErrorActionPreference = 'Stop'

if (-not $RepoRoot) {
    $RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..\..')).Path
}

$manifest = Join-Path $RepoRoot 'Cargo.toml'
if (-not (Test-Path $manifest)) {
    throw "Cargo.toml not found under $RepoRoot; pass -RepoRoot explicitly."
}

Write-Host "Building pidges from $RepoRoot"
& cargo build --release --manifest-path $manifest
if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release failed."
}

$source = Join-Path $RepoRoot 'target\release\pidges.exe'
$binary = Join-Path $InstallDir 'pidges.exe'
New-Item -ItemType Directory -Force $InstallDir | Out-Null
New-Item -ItemType Directory -Force $Store | Out-Null
Copy-Item $source $binary -Force

Write-Host "Installed $binary"
& $binary --store $Store --print-store
if ($LASTEXITCODE -ne 0) {
    throw "The installed pidges binary did not start."
}

if ($RegisterClaude) {
    if (-not (Get-Command claude -ErrorAction SilentlyContinue)) {
        Write-Warning "claude was not found on PATH; skipping Claude Code registration."
    } else {
        & claude mcp remove --scope user pidges 2>$null | Out-Null
        & claude mcp add --scope user pidges -- $binary --store $Store
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "Claude Code registration failed; run 'claude mcp add' manually."
        }
    }
}

if ($RegisterOpenCode) {
    if (-not (Get-Command opencode -ErrorAction SilentlyContinue)) {
        Write-Warning "opencode was not found on PATH; skipping OpenCode registration."
    } else {
        & opencode mcp add pidges --global -- $binary --store $Store
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "OpenCode registration failed; run 'opencode mcp add' manually."
        }
    }
}

if ($RegisterAntigravity) {
    $configPath = Join-Path $env:USERPROFILE '.gemini\config\mcp_config.json'
    $configDir = Split-Path $configPath
    New-Item -ItemType Directory -Force $configDir | Out-Null
    if (Test-Path $configPath) {
        $backup = "$configPath.bak-$(Get-Date -Format yyyyMMddHHmmss)"
        Copy-Item $configPath $backup
        $config = Get-Content $configPath -Raw | ConvertFrom-Json
    } else {
        $config = [pscustomobject]@{}
    }
    if (-not $config.PSObject.Properties['mcpServers']) {
        $config | Add-Member -NotePropertyName mcpServers -NotePropertyValue ([pscustomobject]@{})
    }
    $entry = [pscustomobject]@{
        command = $binary
        args = @('--store', $Store)
    }
    $config.mcpServers | Add-Member -NotePropertyName pidges -NotePropertyValue $entry -Force
    $json = $config | ConvertTo-Json -Depth 20
    [System.IO.File]::WriteAllText($configPath, $json, [System.Text.UTF8Encoding]::new($false))
    Write-Host "Updated $configPath"
}

if ($InstallSkill) {
    $skillSource = Join-Path $RepoRoot '.agents\skills\pidges'
    if (-not (Test-Path $skillSource)) {
        throw "Skill source not found at $skillSource"
    }
    $destinations = @(
        (Join-Path $env:USERPROFILE '.agents\skills\pidges'),
        (Join-Path $env:USERPROFILE '.claude\skills\pidges'),
        (Join-Path $env:USERPROFILE '.config\opencode\skills\pidges')
    )
    foreach ($destination in $destinations) {
        New-Item -ItemType Directory -Force (Split-Path $destination) | Out-Null
        if (Test-Path $destination) {
            Remove-Item $destination -Recurse -Force
        }
        Copy-Item $skillSource $destination -Recurse -Force
        Write-Host "Installed skill at $destination"
    }
}

Write-Host ''
Write-Host 'Next steps:'
Write-Host "1. Ensure every agent uses --store $Store"
Write-Host '2. Restart or reload the agent so it discovers the pidges MCP tools'
Write-Host '3. Append assets/AGENTS.md to the agent''s global instructions'
Write-Host '4. Ask one agent to remember a fact and another to recall it'
Write-Host ''
Write-Host 'Manual registration commands:'
Write-Host "  claude mcp add --scope user pidges -- `"$binary`" --store `"$Store`""
Write-Host "  opencode mcp add pidges --global -- `"$binary`" --store `"$Store`""
