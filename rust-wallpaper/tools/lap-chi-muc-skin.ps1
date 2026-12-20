# Lap chi muc (index) skin Rainmeter tren GitHub.
# CHI LIET KE: ten repo, tac gia, mo ta, sao, giay phep. KHONG tai, KHONG sao chep file skin.
# Ket qua: rainmeter-index.json (UTF-8). Dua file nay vao repo HordSky/sky-wallpaper.
#
# Chay:   .\lap-chi-muc-skin.ps1
# Nhanh hon (co token GitHub, tuy chon):  $env:GITHUB_TOKEN = "ghp_..." ; .\lap-chi-muc-skin.ps1
# Khong co token: GitHub cho 10 lan tim kiem/phut, script tu cho giua cac lan.

param(
    [string]$Token = $env:GITHUB_TOKEN,
    [string]$Out = "rainmeter-index.json",
    [int]$MaxPages = 10
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$headers = @{ 'User-Agent' = 'sky-wallpaper-indexer'; 'Accept' = 'application/vnd.github+json' }
if ($Token) { $headers['Authorization'] = "Bearer $Token" }
$delay = 7
if ($Token) { $delay = 2 }

# Giay phep cho phep dua ban sao (da chuyen sang JSON) vao repo, kem ghi cong tac gia.
$permissive = @('MIT', 'Apache-2.0', 'CC0-1.0', 'CC-BY-4.0', 'CC-BY-3.0', 'BSD-2-Clause', 'BSD-3-Clause', 'ISC', 'Unlicense', '0BSD')
$queries = @('topic:rainmeter', 'topic:rainmeter-skin', 'topic:rainmeter-skins')

$seen = @{}
$items = New-Object System.Collections.Generic.List[object]

foreach ($q in $queries) {
    Write-Host "Truy van: $q"
    for ($page = 1; $page -le $MaxPages; $page++) {
        $url = "https://api.github.com/search/repositories?q=" + [uri]::EscapeDataString($q) + "&sort=stars&order=desc&per_page=100&page=$page"
        $r = $null
        for ($try = 1; $try -le 3; $try++) {
            try {
                $r = Invoke-RestMethod -Uri $url -Headers $headers
                break
            }
            catch {
                Write-Warning ("Loi lan " + $try + " (" + $q + ", trang " + $page + "): " + $_.Exception.Message)
                Start-Sleep -Seconds 30
            }
        }
        Start-Sleep -Seconds $delay
        if (-not $r -or -not $r.items -or $r.items.Count -eq 0) { break }

        foreach ($it in $r.items) {
            if ($it.fork) { continue }
            if ($seen.ContainsKey($it.full_name)) { continue }
            $seen[$it.full_name] = $true

            $spdx = 'KHONG-GHI'
            if ($it.license -and $it.license.spdx_id) { $spdx = $it.license.spdx_id }

            $items.Add([pscustomobject][ordered]@{
                repo          = $it.full_name
                url           = $it.html_url
                description   = $it.description
                stars         = $it.stargazers_count
                license       = $spdx
                bundle_ok     = ($permissive -contains $spdx)
                archived      = [bool]$it.archived
                pushed_at     = $it.pushed_at
                default_branch = $it.default_branch
                size_kb       = $it.size
            })
        }
        Write-Host ("  trang " + $page + ": tong " + $items.Count + " repo")
        if ($r.items.Count -lt 100) { break }
    }
}

$doc = [ordered]@{
    schema    = 1
    generated = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    count     = $items.Count
    repos     = $items.ToArray()
}
$json = ConvertTo-Json -InputObject $doc -Depth 5

if ([IO.Path]::IsPathRooted($Out)) { $full = $Out } else { $full = Join-Path (Get-Location).Path $Out }
[IO.File]::WriteAllText($full, $json, (New-Object System.Text.UTF8Encoding($false)))

Write-Host ""
Write-Host ("Xong: " + $items.Count + " repo -> " + $full)
$ok = ($items | Where-Object { $_.bundle_ok }).Count
Write-Host ("  Giay phep cho phep dua ban sao vao repo: " + $ok)
Write-Host ("  Chi lien ket (GPL, khong ghi giay phep, v.v.): " + ($items.Count - $ok))
$items | Group-Object license | Sort-Object Count -Descending | Select-Object -First 10 | ForEach-Object { Write-Host ("    " + $_.Name + ": " + $_.Count) }
