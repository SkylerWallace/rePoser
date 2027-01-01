# Run from the repository root with rePoser paused and an existing save in gameplay.
[CmdletBinding()]
param(
    [ValidateSet('Probe','Play','Stop','Collect')]
    [string]$Mode = 'Collect',
    [string[]]$Scene,
    [switch]$Resume,
    [string]$Runtime
)
$ErrorActionPreference = 'Stop'
$folder = Join-Path $PSScriptRoot '../target/cutscene-audit'
if (-not $Runtime) {
    $base = Join-Path $env:LOCALAPPDATA 'RebirthCharacterPoseStudio/native-runtime'
    $Runtime = (Get-ChildItem $base -Directory | Sort-Object LastWriteTime -Descending |
        Select-Object -First 1).FullName
}
$log = Join-Path $Runtime 'cutscene-audit.tsv'
if (Test-Path -LiteralPath $log) {
    Copy-Item -LiteralPath $log -Destination (Join-Path $folder ("live-" + (Split-Path $Runtime -Leaf) + ".tsv"))
}
if ($Mode -eq 'Collect') { return }
$command = "rfportrait_audit " + $Mode.ToLowerInvariant()
if ($Mode -ne 'Stop') {
    $catalog = Import-Csv (Join-Path $folder 'report.tsv') -Delimiter ([char]9)
    if (-not $Scene) {
        if ($Mode -eq 'Play') { throw 'Specify individual scenes to start playback.' }
        $Scene = $catalog.Scene
    }
    foreach ($id in $Scene) {
        if ($id -cnotmatch '^EV_[A-Z0-9]+_[0-9]+$' -or $id -cnotin $catalog.Scene) {
            throw "Unknown scene $id"
        }
    }
    if ($Resume) {
        $passed = @{}
        foreach ($file in Get-ChildItem $folder -Filter 'live-*.tsv' | Sort-Object LastWriteTime) {
            foreach ($line in Get-Content $file.FullName) {
                $time, $kind, $key, $status, $detail = $line -split ([char]9), 5
                if ($kind -eq $Mode -and $status -ne 'finished') {
                    $passed[$key] = $status -in 'ready','advanced' -and $detail.EndsWith('absent=')
                }
            }
        }
        $Scene = @($Scene | Where-Object { -not $passed[$_] })
        if (-not $Scene) { return }
    }
    $command += ' ' + ($Scene -join ' ')
}
$path = Join-Path $Runtime 'portrait-command.txt'
if (Test-Path -LiteralPath $path) { throw 'The studio command queue is busy.' }
$tmp = Join-Path $Runtime ('audit-' + [guid]::NewGuid() + '.tmp')
[IO.File]::WriteAllText($tmp, $command)
[IO.File]::Move($tmp, $path)
