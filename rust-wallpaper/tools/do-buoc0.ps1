<#
  Đo rwp-player trong N giây ở một chế độ chạy. CHƯA ĐƯỢC CHẠY THỬ trên Windows thật
  (được viết ở môi trường không có PowerShell/Windows) - nếu lỗi cú pháp, báo lại dòng lỗi.

  Điều kiện: đã Áp dụng một hình nền trong Studio (player tự nạp lại từ settings.json),
  Studio đã đóng. ĐỪNG phóng to/toàn màn hình cửa sổ nào khi đang đo: Hard Pause sẽ dừng
  player và số đo sẽ trống. (Cửa sổ PowerShell để cỡ thường là được.)

  Ví dụ:
    .\tools\do-buoc0.ps1 -Name cu      -PlayerArgs '--old-pacing'
    .\tools\do-buoc0.ps1 -Name moi
    .\tools\do-buoc0.ps1 -Name lat2    -PlayerArgs '--latency=2'
    .\tools\do-buoc0.ps1 -Name sync1   -PlayerArgs '--sync=1'
    .\tools\do-buoc0.ps1 -Name notrim  -PlayerArgs '--no-trim' -Seconds 300
#>
param(
    [string]$Name = 'moi',
    [string[]]$PlayerArgs = @(),
    [int]$Seconds = 120,
    [string]$Exe = (Join-Path $PSScriptRoot '..\prebuilt\rwp-player.exe')
)
$ErrorActionPreference = 'Stop'
$log = Join-Path $env:LOCALAPPDATA 'RustWallpaper\player.log'

Get-Process rwp-player -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
if (Test-Path $log) { Remove-Item $log -Force }

$p = Start-Process -FilePath $Exe -ArgumentList (@('--measure') + $PlayerArgs) -PassThru
Write-Host "Chạy '$Name': $Exe --measure $($PlayerArgs -join ' ')  (PID $($p.Id))"
Write-Host 'Chờ 20 giây cho player nạp hình nền và ổn định...'
Start-Sleep -Seconds 20

$id = $p.Id
$paths = @(
    '\Process(rwp-player*)\Working Set - Private',
    '\Process(rwp-player*)\IO Read Bytes/sec',
    "\GPU Process Memory(pid_${id}_*)\Dedicated Usage",
    "\GPU Process Memory(pid_${id}_*)\Shared Usage",
    '\PhysicalDisk(_Total)\Disk Read Bytes/sec'
)
$n = [Math]::Max(1, [int]($Seconds / 5))
Write-Host "Lấy mẫu $n lần, mỗi 5 giây (~$Seconds giây)..."
$samples = Get-Counter -Counter $paths -SampleInterval 5 -MaxSamples $n -ErrorAction SilentlyContinue

$rows = $samples | ForEach-Object { $_.CounterSamples } | Group-Object Path | ForEach-Object {
    $v = $_.Group | ForEach-Object { $_.CookedValue }
    $m = $v | Measure-Object -Average -Maximum
    [pscustomobject]@{
        ChiSo   = ($_.Name -replace '^.*\\(process|gpu process memory|physicaldisk)\(', '$1(')
        TrungBinh_MB = [Math]::Round($m.Average / 1MB, 2)
        LonNhat_MB   = [Math]::Round($m.Maximum / 1MB, 2)
    }
}
Write-Host "`n=== Bộ đếm hệ thống (MB hoặc MB/s) ==="
$rows | Format-Table -AutoSize

$p.Refresh()
Write-Host ("Commit (PrivateMemorySize64): {0:N1} MB | WorkingSet64: {1:N1} MB" -f ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB))

Write-Host "`n=== Số đo do chính player ghi (player.log) ==="
if (Test-Path $log) {
    Select-String -Path $log -Pattern 'GPU:|Timer:|Nạp ' -Encoding UTF8 | Select-Object -First 4 | ForEach-Object { $_.Line }
    Select-String -Path $log -Pattern '\[đo' -Encoding UTF8 | Select-Object -Last 12 | ForEach-Object { $_.Line }
} else {
    Write-Host 'Không thấy player.log.'
}

Write-Host "`nLưu ý: 'IO Read Bytes/sec' của Process gồm cả phần đọc từ bộ đệm; số ĐỌC Ổ THẬT là dòng PhysicalDisk (toàn máy, nên tắt các app khác khi đo).`nCòn phải đối chiếu tay: Task Manager (tab Processes, cột Memory), tab Details (Dedicated/Shared GPU memory),"
Write-Host 'Performance > Disk và Resource Monitor. Chạy xong, thoát player từ khay hoặc: Stop-Process -Name rwp-player'
