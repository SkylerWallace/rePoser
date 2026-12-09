$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$staging = Join-Path $repo ('target/cue4parse-export-' + [guid]::NewGuid())
$project = Join-Path $PSScriptRoot 'reposer-export.csproj'
$bundle = Join-Path $repo 'reposer-cue4parse.zip'
$temporaryBundle = Join-Path $staging 'bundle.zip'
$publish = Join-Path $staging 'publish'

dotnet publish $project -c Release -p:RestoreLockedMode=true -o $publish
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'CUE4Parse.LICENSE'), (Join-Path $PSScriptRoot 'CUE4Parse.NOTICE') -Destination $publish
Compress-Archive -Path (Join-Path $publish '*') -DestinationPath $temporaryBundle
Move-Item -LiteralPath $temporaryBundle -Destination $bundle -Force
Get-Item -LiteralPath $bundle
