# Prepare the private PostgreSQL cluster shipped with the Windows installer.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$port = 55432
$dataRoot = Join-Path $env:LOCALAPPDATA "MarathonManager"
$cluster = Join-Path $dataRoot "pgdata"
$log = Join-Path $dataRoot "postgres.log"
$profile = Join-Path $root ".env"
$pgBin = Join-Path $root "pgsql\bin"
$initdb = Join-Path $pgBin "initdb.exe"
$pgCtl = Join-Path $pgBin "pg_ctl.exe"
$pgIsReady = Join-Path $pgBin "pg_isready.exe"
$psql = Join-Path $pgBin "psql.exe"

function Fail([string]$message) {
    throw "MarathonManager: $message"
}

if (-not (Test-Path $initdb)) { Fail "PostgreSQL is missing from this installation." }
New-Item -ItemType Directory -Force -Path $dataRoot | Out-Null

if (-not (Test-Path (Join-Path $cluster "PG_VERSION"))) {
    if (Test-Path $cluster) { Fail "Found $cluster but it is not a PostgreSQL cluster. Existing files were not changed." }
    & $initdb -D $cluster -U postgres --auth=trust --encoding=UTF8 | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail "Cannot initialize the local PostgreSQL cluster." }
}

& $pgIsReady -h 127.0.0.1 -p $port | Out-Null
if ($LASTEXITCODE -ne 0) {
    & $pgCtl -D $cluster -l $log -o "-p $port -c listen_addresses=127.0.0.1 -c unix_socket_directories=$dataRoot" -w start | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail "PostgreSQL did not start on 127.0.0.1:$port. See $log." }
}

function Invoke-Admin([string]$sql) {
    $sql | & $psql -XwqAt -h 127.0.0.1 -p $port -U postgres -d postgres
    if ($LASTEXITCODE -ne 0) { Fail "PostgreSQL setup query failed." }
}

$role = (Invoke-Admin "SELECT CASE WHEN rolcanlogin AND NOT rolsuper THEN 'login' ELSE 'unsafe' END FROM pg_roles WHERE rolname = 'marathon'").Trim()
if ($role -eq "unsafe") { Fail "The existing marathon role is not a regular login." }
if ([string]::IsNullOrWhiteSpace($role)) {
    if (Test-Path $profile) { Fail "Found $profile but no matching login. Existing settings were not changed." }
    $bytes = New-Object byte[] 24
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $password = -join ($bytes | ForEach-Object { $_.ToString("x2") })
    $lines = @(
        "LOCAL_DATABASE_URL=postgres://marathon:${password}@127.0.0.1:${port}/marathon_local",
        "CENTRAL_DATABASE_URL=postgres://marathon:${password}@127.0.0.1:${port}/marathon_central"
    )
    Set-Content -Path $profile -Value $lines -Encoding ascii
    Invoke-Admin "SET password_encryption = 'scram-sha-256'; CREATE ROLE marathon LOGIN PASSWORD '$password';" | Out-Null
} elseif (-not (Test-Path $profile)) {
    Fail "The marathon login exists, but $profile is missing. Existing databases were not changed."
}

Invoke-Admin @"
SELECT format('CREATE DATABASE %I OWNER marathon', db)
FROM (VALUES ('marathon_local'), ('marathon_central')) AS wanted(db)
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = db)
\gexec
"@ | Out-Null

$desktop = [Environment]::GetFolderPath("Desktop")
$shortcutPath = Join-Path $desktop "MarathonManager.lnk"
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($shortcutPath)
$shortcut.TargetPath = Join-Path $root "MarathonManager.cmd"
$shortcut.WorkingDirectory = $root
$shortcut.WindowStyle = 1
$shortcut.Description = "MarathonManager race desk"
$exe = Join-Path $root "marathon-manager.exe"
if (Test-Path $exe) { $shortcut.IconLocation = "$exe,0" }
$shortcut.Save()

Write-Output "Local PostgreSQL is ready on 127.0.0.1:$port."
