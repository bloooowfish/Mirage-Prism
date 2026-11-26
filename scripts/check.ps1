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

function Invoke-SingleFixtureTest([string]$TestName, [switch]$Ignored) {
    $testArgs = @('test', '--locked', '--all-features', '--bin', 'mirage-prism', $TestName, '--', '--exact', '--nocapture')
    if ($Ignored) { $testArgs += '--ignored' }
    $lines = @(& cargo @testArgs)
    $exitCode = $LASTEXITCODE
    $lines
    if ($exitCode -ne 0 -or -not ($lines -match '^test result: ok\. 1 passed;')) {
        throw "Required fixture check did not pass exactly once: $TestName (exit $exitCode)."
    }
}

function Invoke-QuickTests {
    $oldGame = $env:MIRAGE_GAME_DIR
    $oldDb = $env:MIRAGE_DB_PATH
    $missing = Join-Path ([System.IO.Path]::GetTempPath()) ("mirage-no-fixtures-" + [guid]::NewGuid())
    try {
        $env:MIRAGE_GAME_DIR = Join-Path $missing 'game'
        $env:MIRAGE_DB_PATH = Join-Path $missing 'world.db'
        Invoke-Gate 'logic without installed assets' { cargo test --locked --all-features tests::logic:: }
        Invoke-Gate 'pure portions of retail suites' { cargo test --locked --all-features quick_no_assets_ }
        Invoke-Gate 'database with temporary fixtures' { cargo test --locked --all-features tests::database:: }
    } finally {
        $env:MIRAGE_GAME_DIR = $oldGame
        $env:MIRAGE_DB_PATH = $oldDb
    }
}

Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $python = (Get-Command python -CommandType Application -ErrorAction Stop).Source
    if ($Mode -eq 'full') {
        Invoke-Gate 'required retail, estate, client and D3D11 fixtures' {
            Invoke-SingleFixtureTest 'tests::required_installation::stage4_full_profile_opens_retail_assets_estate_and_graphics'
        }
    }
    if ($SkipFormatForC0a) {
        Write-Host '[fmt] skipped for C0a'
    } else {
        Invoke-Gate 'fmt' { cargo fmt --all -- --check }
    }
    Invoke-Gate 'source guardrails' { & $python "$PSScriptRoot/source_guard.py" }
    Invoke-Gate 'clippy dev' { cargo clippy --locked --all-targets -- -D warnings }

    if ($Mode -eq 'quick') {
        Invoke-QuickTests
    } else {
        Invoke-Gate 'clippy all features' { cargo clippy --locked --all-targets --all-features -- -D warnings }
        Invoke-Gate 'clippy release' { cargo clippy --locked --all-targets --release -- -D warnings }
        Invoke-Gate 'tests all features' { cargo test --locked --all-targets --all-features }
        Invoke-Gate 'tests release' { cargo test --locked --release }
        if ($env:MIRAGE_MAKEPLACE_SAVES) {
            Invoke-Gate 'user-supplied MakePlace library (read only)' {
                Invoke-SingleFixtureTest 'tests::sqpack::housing::sqpack_installed_makeplace_library_resolves_without_writes' -Ignored
            }
        } else {
            Write-Host '[optional MakePlace library] skipped; MIRAGE_MAKEPLACE_SAVES was not supplied.'
        }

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
