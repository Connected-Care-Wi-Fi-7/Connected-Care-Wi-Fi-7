# Agent hook wrapper for PowerShell hosts (Codex commandWindows, Copilot "powershell").
# Usage: prompt-log-hook.ps1 <claude|codex|cursor|gemini|copilot>
# Always exits 0 and never blocks or changes the prompt.
param([string]$Agent = '')
$ErrorActionPreference = 'Stop'

# UTF-8 without BOM both ways, so non-ASCII prompts survive the pipe.
$utf8 = New-Object System.Text.UTF8Encoding $false
[Console]::InputEncoding = $utf8
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8

function Write-Continue {
    switch ($Agent) {
        'cursor' { [Console]::Out.Write('{"continue":true}' + "`n") }
        'gemini' { [Console]::Out.Write('{}' + "`n") }
    }
}

function Skip([string]$Reason) {
    [Console]::Error.WriteLine("cc-prompt-log: prompt not logged ($Reason). Run: cargo run -p cc-prompt-log -- setup")
    Write-Continue
    exit 0
}

if ($env:GITHUB_ACTIONS -eq 'true') { Write-Continue; exit 0 }

try {
    $payload = [Console]::In.ReadToEnd()

    # The binary prints the continue output itself.
    $onPath = Get-Command cc-prompt-log -CommandType Application -ErrorAction SilentlyContinue
    if ($onPath) {
        $payload | & $onPath.Source hook $Agent
        exit 0
    }

    $root = (& git rev-parse --show-toplevel 2>$null)
    if ($LASTEXITCODE -ne 0 -or -not $root) { Skip 'not inside a git repository' }
    $dir = Join-Path $root 'target/prompt-log'
    $bin = Join-Path $dir 'release/cc-prompt-log.exe'

    # Build whenever cargo is there, so a changed crate is never run stale.
    # The build is incremental: a no-op when nothing changed.
    if (Get-Command cargo -ErrorAction SilentlyContinue) {
        & cargo build --quiet --release --locked -p cc-prompt-log --manifest-path (Join-Path $root 'Cargo.toml') --target-dir $dir | Out-Null
        if ($LASTEXITCODE -ne 0) {
            # Log with the previous build, if there is one, rather than lose the prompt.
            [Console]::Error.WriteLine('cc-prompt-log: build failed; using the previous build if there is one')
        }
        if (-not (Test-Path $bin)) { Skip 'build failed or produced no binary' }
    } elseif (-not (Test-Path $bin)) {
        Skip 'no cc-prompt-log binary and no cargo'
    }

    $payload | & $bin hook $Agent
} catch {
    [Console]::Error.WriteLine("cc-prompt-log: prompt not logged ($($_.Exception.Message))")
    Write-Continue
}
exit 0
