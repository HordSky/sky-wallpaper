# Chạy script này trong PowerShell, từ thư mục rust-wallpaper (nơi chứa file này).
# Yêu cầu máy đã có: Rust (rustup + target x86_64-pc-windows-msvc, mặc định khi cài rustup trên Windows)
#                    và NSIS (makensis) - tải tại https://nsis.sourceforge.io/Download rồi thêm vào PATH,
#                    hoặc cài bằng: winget install NSIS.NSIS
# Kết quả: .\SkyWallpaper-1.2.6-setup.exe

$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
Set-Location $root

# Client ID cua GitHub App: lay tu bien moi truong hoac tep da luu; sai thi hoi 1 lan roi luu lai.
$idFile = Join-Path $HOME "sky-client-id.txt"
$pattern = '^(Iv|Ov)[A-Za-z0-9.]{14,}$'
$id = "$env:SKY_GH_CLIENT_ID".Trim()
if (($id -notmatch $pattern -or $id -match '\.\.|x{6}') -and (Test-Path $idFile)) {
    $id = "$(Get-Content $idFile -Raw)".Trim()
}
if ($id -notmatch $pattern -or $id -match '\.\.|x{6}') {
    $id = "$(Read-Host 'Dan Client ID cua GitHub App (bat dau bang Iv)')".Trim()
    if ($id -notmatch $pattern -or $id -match '\.\.|x{6}') {
        throw "Client ID khong dung. Lay o GitHub > Settings > Developer settings > GitHub Apps > sky wallpaper."
    }
}
Set-Content -Path $idFile -Value $id
$env:SKY_GH_CLIENT_ID = $id

Write-Host "== 1/3 Build rwp-studio, rwp-player (release) ==" -ForegroundColor Cyan
cargo build --release -p rwp-studio -p rwp-player -p rwp-switcher
if ($LASTEXITCODE -ne 0) { throw "cargo build loi, dung lai (khong dong goi ban cu)." }

$bin = Join-Path $root "target\release"
$out = Join-Path $root "SkyWallpaper-1.2.6-setup.exe"
$icon = Join-Path $root "crates\rwp-studio\sky.ico"
$nsi = Join-Path $root "installer\sky-wallpaper.nsi"

foreach ($exe in @("rwp-studio.exe","rwp-player.exe","rwp-switcher.exe")) {
    $p = Join-Path $bin $exe
    if (-not (Test-Path $p)) {
        Write-Warning "Thieu $p - kiem tra lai buoc build o tren (co the crate nay chua co trong workspace ban dang dung)."
    }
}

Write-Host "== 2/3 Dong goi installer bang NSIS ==" -ForegroundColor Cyan
# Tu tim NSIS trong cac thu muc cai mac dinh; chua co thi cai bang winget.
function Add-Nsis {
    foreach ($d in @("${env:ProgramFiles(x86)}\NSIS", "$env:ProgramFiles\NSIS", "$env:LOCALAPPDATA\Programs\NSIS")) {
        if (Test-Path (Join-Path $d "makensis.exe")) { $env:Path = "$d;$env:Path"; return }
    }
}
Add-Nsis
if (-not (Get-Command makensis -ErrorAction SilentlyContinue)) {
    winget install --id NSIS.NSIS -e --accept-source-agreements --accept-package-agreements
    Add-Nsis
}
$makensis = Get-Command makensis -ErrorAction SilentlyContinue
if (-not $makensis) {
    throw "Khong tim thay makensis trong PATH. Cai NSIS: winget install NSIS.NSIS  (roi mo lai PowerShell)"
}
makensis "-DBIN=$bin" "-DICON=$icon" "-DOUT=$out" $nsi
if ($LASTEXITCODE -ne 0) { throw "makensis loi, khong tao duoc bo cai." }

Write-Host "== 3/3 Xong ==" -ForegroundColor Green
Write-Host "File cai dat: $out"

