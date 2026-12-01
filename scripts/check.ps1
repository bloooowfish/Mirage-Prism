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

$AppPackage = 'mirage-prism'
# Workspace library crates (layered lowest first); each is clippy-checked standalone in full mode.
$LibPackages = @('ffxiv-assets', 'ffxiv-scene', 'ffxiv-renderer', 'mirage-housing', 'mirage-ui')

function Invoke-Gate([string]$Name, [scriptblock]$Command) {
    Write-Host "[$Name]"
    & $Command
    if ($LASTEXITCODE -ne 0) {
        throw "$Name failed (exit $LASTEXITCODE)."
    }
}

function Invoke-SingleFixtureTest([string]$TestName, [switch]$Ignored) {
    $testArgs = @('test', '--locked', '--all-features', '-p', $AppPackage, '--bin', $AppPackage, $TestName, '--', '--exact', '--nocapture')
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
        # Unit-test targets of every workspace member (library + binary); integration tests
        # under tests/ need the built executable and run only in the full gate.
        Invoke-Gate 'logic without installed assets' { cargo test --locked --workspace --all-features --lib --bins tests::logic:: }
        Invoke-Gate 'pure portions of retail suites' { cargo test --locked --workspace --all-features --lib --bins quick_no_assets_ }
        Invoke-Gate 'database with temporary fixtures' { cargo test --locked --workspace --all-features --lib --bins tests::database:: }
    } finally {
        $env:MIRAGE_GAME_DIR = $oldGame
        $env:MIRAGE_DB_PATH = $oldDb
    }
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $RepoRoot
$oldClippyConf = $env:CLIPPY_CONF_DIR
try {
    # One workspace-root clippy.toml governs every member; ignore any ambient override.
    $env:CLIPPY_CONF_DIR = $RepoRoot
    $python = (Get-Command python -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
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
    Invoke-Gate 'clippy dev' { cargo clippy --locked --workspace --all-targets -- -D warnings }

    if ($Mode -eq 'quick') {
        Invoke-QuickTests
    } else {
        Invoke-Gate 'clippy all features' { cargo clippy --locked --workspace --all-targets --all-features -- -D warnings }
        Invoke-Gate 'clippy release' { cargo clippy --locked --workspace --all-targets --release -- -D warnings }
        # Each library crate on its own: no workspace feature unification (test-hooks stays off
        # for the crate under test, and each lower layer must build without its dependents).
        foreach ($lib in $LibPackages) {
            Invoke-Gate "clippy $lib standalone" { cargo clippy --locked -p $lib --all-targets -- -D warnings }
        }
        Invoke-Gate 'tests all features' { cargo test --locked --workspace --all-targets --all-features }
        Invoke-Gate 'tests release' { cargo test --locked --workspace --release }
        if ($env:MIRAGE_MAKEPLACE_SAVES) {
            Invoke-Gate 'user-supplied MakePlace library (read only)' {
                Invoke-SingleFixtureTest 'tests::sqpack::housing::sqpack_installed_makeplace_library_resolves_without_writes' -Ignored
            }
        } else {
            Write-Host '[optional MakePlace library] skipped; MIRAGE_MAKEPLACE_SAVES was not supplied.'
        }

        Write-Host '[default release build]'
        # Build only the application binary so no other member or dev-dependency feature
        # (for example the core crates' test-hooks) can unify into the audited executable.
        $messages = @(cargo build --locked --release -p $AppPackage --bin $AppPackage --message-format=json-render-diagnostics)
        if ($LASTEXITCODE -ne 0) { throw "Release build failed (exit $LASTEXITCODE)." }
        $parsed = @($messages | ForEach-Object { $_ | ConvertFrom-Json })
        $hooked = @($parsed | Where-Object {
            $_.reason -eq 'compiler-artifact' -and $_.features -contains 'test-hooks'
        })
        if ($hooked.Count -ne 0) { throw 'Default release build enabled the test-hooks feature.' }
        $binaries = @($parsed | Where-Object {
            $_.reason -eq 'compiler-artifact' -and $_.target.name -eq $AppPackage -and
            $_.target.kind -contains 'bin' -and $_.executable
        })
        if ($binaries.Count -ne 1) { throw 'Expected one default release executable from Cargo.' }
        $exe = $binaries[0].executable
        Invoke-Gate 'default release PE and help' { & $python "$PSScriptRoot/release_audit.py" $exe }
    }
    Write-Host "Passed $Mode gate."
} finally {
    $env:CLIPPY_CONF_DIR = $oldClippyConf
    Pop-Location
}
