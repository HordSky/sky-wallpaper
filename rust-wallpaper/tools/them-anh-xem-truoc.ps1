# Them truong "preview" (link anh xem truoc) vao rainmeter-index.json.
# Lay ANH DAU TIEN trong README cua tung repo (bo qua huy hieu/badge, svg). Chi ghi LINK, KHONG tai anh ve.
# Anh dau tien co the la logo hoac banner chu khong phai anh chup skin.
#
# Chay (sua duong dan neu can):
#   .\them-anh-xem-truoc.ps1 -Index "C:\Users\Hord_\sky-wallpaper-lib\rainmeter-index.json"
# Chay lai an toan: repo da co ket qua thi bo qua (them -Lai de lam lai tat ca).

param(
    [string]$Index = "rainmeter-index.json",
    [switch]$Lai
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

if ([IO.Path]::IsPathRooted($Index)) { $full = $Index } else { $full = Join-Path (Get-Location).Path $Index }
if (-not (Test-Path -LiteralPath $full)) { throw "Khong thay file: $full" }

$doc = Get-Content -LiteralPath $full -Raw -Encoding UTF8 | ConvertFrom-Json

$bad    = '(shields\.io|badge|travis-ci|/workflows/|buymeacoffee|ko-fi|paypal|patreon|\.svg(\?|$))'
$okExt  = '\.(png|jpe?g|gif|webp)(\?|$)'
$rxMd   = [regex]'!\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)'
$rxHtml = [regex]'(?i)<img[^>]+src=["'']([^"'']+)["'']'

function Get-Readme([string]$repo, [string]$branch) {
    foreach ($name in @('README.md', 'readme.md', 'Readme.md', 'README.MD')) {
        try {
            $resp = Invoke-WebRequest -Uri "https://raw.githubusercontent.com/$repo/$branch/$name" -UseBasicParsing -TimeoutSec 15
            $c = $resp.Content
            if ($c -is [byte[]]) { $c = [Text.Encoding]::UTF8.GetString($c) }
            if ($c) { return [string]$c }
        }
        catch { }
    }
    return $null
}

function Get-Preview([string]$txt, [string]$repo, [string]$branch) {
    $cands = New-Object System.Collections.Generic.List[string]
    foreach ($m in $rxMd.Matches($txt))   { $cands.Add($m.Groups[1].Value) }
    foreach ($m in $rxHtml.Matches($txt)) { $cands.Add($m.Groups[1].Value) }
    foreach ($c in $cands) {
        if ($c -match $bad) { continue }
        $u = $c.Trim()
        if ($u -notmatch '^https?://') {
            $u = "https://raw.githubusercontent.com/$repo/$branch/" + ($u -replace '^\.?/', '')
        }
        $u = $u -replace '^http://', 'https://'
        $u = $u -replace '^https://github\.com/([^/]+/[^/]+)/(blob|raw)/', 'https://raw.githubusercontent.com/$1/'
        if (($u -match $okExt) -or ($u -match 'user-images\.githubusercontent\.com') -or ($u -match 'github\.com/user-attachments/assets/')) {
            return $u
        }
    }
    return $null
}

function Save-Index {
    $json = ConvertTo-Json -InputObject $doc -Depth 6
    [IO.File]::WriteAllText($full, $json, (New-Object System.Text.UTF8Encoding($false)))
}

$n = 0
$found = 0
$total = @($doc.repos).Count
foreach ($r in $doc.repos) {
    $n++
    $has = $null -ne $r.PSObject.Properties['preview']
    if ($has -and -not $Lai) {
        if ($r.preview) { $found++ }
        continue
    }
    $branch = $r.default_branch
    if (-not $branch) { $branch = 'main' }
    $prev = ''
    $txt = Get-Readme $r.repo $branch
    if ($txt) {
        $p = Get-Preview $txt $r.repo $branch
        if ($p) { $prev = $p; $found++ }
    }
    $r | Add-Member -NotePropertyName preview -NotePropertyValue $prev -Force
    if (($n % 25) -eq 0) { Write-Host ("  " + $n + "/" + $total + " (co anh: " + $found + ")") }
    if (($n % 100) -eq 0) { Save-Index }
    Start-Sleep -Milliseconds 120
}

Save-Index
Write-Host ""
Write-Host ("Xong: " + $total + " repo, co link anh xem truoc: " + $found + " -> " + $full)
