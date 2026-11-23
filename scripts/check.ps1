[CmdletBinding()]
param(
    [ValidateSet('quick', 'full')]
    [string]$Mode = 'quick',
    [switch]$SkipFormatForC0a
)

$ErrorActionPreference = 'Stop'
if ($SkipFormatForC0a -and $Mode -ne 'full') {
    throw '-SkipFormatForC0a applies only to the initial full gate.'
}

function Invoke-Gate([string]$Name, [scriptblock]$Command) {
    Write-Host "[$Name]"
    & $Command
    if ($LASTEXITCODE -ne 0) {
        throw "$Name failed (exit $LASTEXITCODE)."
    }
}

Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $python = (Get-Command python -CommandType Application -ErrorAction Stop).Source
    if ($SkipFormatForC0a) {
        Write-Host '[fmt] skipped for C0a'
    } else {
        Invoke-Gate 'fmt' { cargo fmt --all -- --check }
    }
    Invoke-Gate 'source guardrails' { & $python "$PSScriptRoot/source_guard.py" }
    Invoke-Gate 'clippy dev' { cargo clippy --locked --all-targets -- -D warnings }

    if ($Mode -eq 'quick') {
        Invoke-Gate 'logic without installed assets' { cargo test --locked --all-features tests::logic:: }
        Invoke-Gate 'database with temporary fixtures' { cargo test --locked --all-features tests::database:: }
    } else {
        Invoke-Gate 'clippy all features' { cargo clippy --locked --all-targets --all-features -- -D warnings }
        Invoke-Gate 'clippy release' { cargo clippy --locked --all-targets --release -- -D warnings }
        Invoke-Gate 'tests all features' { cargo test --locked --all-targets --all-features }
        Invoke-Gate 'tests release' { cargo test --locked --release }

        Write-Host '[default release build]'
        $messages = @(cargo build --locked --release --bin mirage-prism --message-format=json-render-diagnostics)
        if ($LASTEXITCODE -ne 0) { throw "Release build failed (exit $LASTEXITCODE)." }
        $binaries = @($messages | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object {
            $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'mirage-prism' -and
            $_.target.kind -contains 'bin' -and $_.executable
        })
        if ($binaries.Count -ne 1) { throw 'Expected one default release executable from Cargo.' }
        $exe = $binaries[0].executable
        Invoke-Gate 'default release PE and help' { & $python "$PSScriptRoot/release_audit.py" $exe }
    }
    Write-Host "Passed $Mode gate."
} finally {
    Pop-Location
}
