# Usage: prepare.ps1 PUB_CACHE
# pub-git/prepare.sh for PowerShell (5.1 and later), which says what it makes and why.
param([Parameter(Mandatory)][string] $PubCache)
$ErrorActionPreference = 'Stop'
$cache = (Resolve-Path -LiteralPath $PubCache).ProviderPath
$git = Join-Path $cache 'git'

function Invoke-Git {
    & git @args
    if ($LASTEXITCODE -ne 0) { throw "git $args failed with exit $LASTEXITCODE" }
}

foreach ($checkout in Get-ChildItem -LiteralPath $git -Directory | Where-Object Name -NE 'cache') {
    $marker = Join-Path $checkout.FullName '.git\pub-packages'
    if (-not (Test-Path -LiteralPath $marker)) { New-Item -ItemType File -Path $marker -Force | Out-Null }
}

$hash = [Security.Cryptography.SHA1]::Create()
foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'list')) {
    if (-not $line -or $line.StartsWith('#')) { continue }
    $url, $rev = $line.Split(' ')
    $name = $url.Substring($url.LastIndexOf('/') + 1) -replace '\.git$' -replace '[^a-zA-Z0-9._-]', '_'
    if ($name.Length -gt 50) { $name = $name.Substring(0, 50) }
    $sha = -join ($hash.ComputeHash([Text.Encoding]::UTF8.GetBytes($url)) | ForEach-Object { $_.ToString('x2') })
    $mirror = Join-Path $git "cache\$name-$sha"
    if (Test-Path -LiteralPath $mirror) { continue }
    $checkout = Join-Path $git "$name-$rev"
    if (-not (Test-Path -LiteralPath $checkout)) { throw "prepare.ps1: no checkout $checkout for $url" }
    $partial = "$mirror.partial"
    if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Recurse -Force }
    New-Item -ItemType Directory -Path (Join-Path $git 'cache') -Force | Out-Null
    Invoke-Git init -q --bare $partial
    Invoke-Git -C $checkout "--git-dir=$partial" --work-tree=. -c core.autocrlf=false add -f '--' '*pubspec.yaml'
    $tree = Invoke-Git "--git-dir=$partial" write-tree
    $commit = Invoke-Git "--git-dir=$partial" -c user.name=ai6 -c user.email=ai6@invalid commit-tree -m "stands for $rev" $tree
    Invoke-Git "--git-dir=$partial" update-ref "refs/replace/$rev" $commit
    Remove-Item -LiteralPath (Join-Path $partial 'index') -Force
    Invoke-Git "--git-dir=$partial" config remote.origin.url $url
    Invoke-Git "--git-dir=$partial" config remote.origin.fetch '+refs/*:refs/*'
    Invoke-Git "--git-dir=$partial" config remote.origin.mirror true
    Move-Item -LiteralPath $partial -Destination $mirror
}
