<#
  Chạy TOÀN BỘ các lần đo liên tiếp và ghi kết quả vào  Downloads\ket-qua-do.txt
  (gửi file đó lại cho mình). Mất khoảng 17 phút. CHƯA được chạy thử trên Windows thật.

  Điều kiện: đã Áp dụng hình nền trong Studio, Studio đã đóng, các app khác đóng hết
  (số đọc ổ PhysicalDisk là của TOÀN MÁY). Đừng phóng to/toàn màn hình cửa sổ nào khi đang đo.
#>
param([int]$Seconds = 90)
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$exe  = Join-Path $root 'prebuilt\rwp-player.exe'
$out  = Join-Path $env:USERPROFILE 'Downloads\ket-qua-do.txt'

$runs = @(
    @{ Name = 'cu-goc';     Args = @('--old-pacing', '--unbuffered'); Sec = $Seconds },  # như bản gốc (+ bộ đo)
    @{ Name = 'moi';        Args = @();                               Sec = $Seconds },  # pacing mới + đọc có đệm
    @{ Name = 'lat2';       Args = @('--latency=2');                  Sec = $Seconds },
    @{ Name = 'sync1';      Args = @('--sync=1');                     Sec = $Seconds },
    @{ Name = 'khong-dem';  Args = @('--unbuffered');                 Sec = $Seconds },  # pacing mới + đọc không đệm
    @{ Name = 'notrim';     Args = @('--no-trim');                    Sec = 300 }        # Bộ nhớ thật khi tắt trim
)

Start-Transcript -Path $out -Force | Out-Null
try {
    Write-Host '=== Máy ==='
    Get-CimInstance Win32_OperatingSystem | ForEach-Object { "$($_.Caption) build $($_.BuildNumber) | RAM trống: {0:N0} MB" -f ($_.FreePhysicalMemory / 1024) }
    Get-CimInstance Win32_Processor | ForEach-Object { "CPU: $($_.Name)" }
    Get-CimInstance Win32_VideoController | ForEach-Object { "GPU: $($_.Name) | driver $($_.DriverVersion)" }
    Get-PhysicalDisk -ErrorAction SilentlyContinue | ForEach-Object { "Ổ: $($_.FriendlyName) | $($_.MediaType) | $($_.BusType)" }
    Write-Host ''

    foreach ($r in $runs) {
        Write-Host "`n################  $($r.Name)  ################"
        & (Join-Path $PSScriptRoot 'do-buoc0.ps1') -Name $r.Name -PlayerArgs $r.Args -Seconds $r.Sec -Exe $exe
    }
}
finally {
    Get-Process rwp-player -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Seconds 1
    Start-Process -FilePath $exe        # trả player về chạy bình thường (không đo)
    Write-Host "`nXONG. Gửi file này cho mình: $out"
    Stop-Transcript | Out-Null
}
