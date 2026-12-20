@echo off
setlocal
cd /d "%~dp0"

echo === Nen Dong (Rust Wallpaper) - build va chay ===

where cargo >nul 2>nul
if errorlevel 1 (
    echo.
    echo [LOI] Khong tim thay Rust toolchain ^(cargo^).
    echo       Cai dat bang PowerShell:  winget install Rustlang.Rustup
    echo       Sau do mo lai cua so terminal va chay lai file nay.
    goto :prebuilt_hint
)

rem --- Toolchain GNU can MinGW binutils ("as") trong PATH de dlltool tao import library ---
set "HOSTLINE="
for /f "tokens=2" %%h in ('rustc -vV ^| findstr /b "host:"') do set "HOSTLINE=%%h"
echo Toolchain Rust: %HOSTLINE%
echo %HOSTLINE% | findstr /i "windows-gnu" >nul
if not errorlevel 1 (
    where as >nul 2>nul
    if errorlevel 1 (
        echo.
        echo [LOI] Toolchain GNU nhung chua co MinGW-w64 ^(as.exe, gcc.exe^) trong PATH.
        echo       Cac crate "windows" can dlltool + as de tao import library; thieu se bao
        echo       "dlltool could not create import library ... CreateProcess".
        echo.
        echo       Cach 1 ^(MinGW qua MSYS2^), chay trong PowerShell:
        echo         winget install --id MSYS2.MSYS2 -e
        echo         C:\msys64\usr\bin\bash.exe -lc "pacman -S --needed --noconfirm mingw-w64-x86_64-toolchain"
        echo         $env:Path = "C:\msys64\mingw64\bin;" + $env:Path
        echo       roi chay lai file nay trong CUNG cua so PowerShell do.
        echo.
        echo       Cach 2 ^(MSVC^): cai Visual Studio Build Tools ^(workload "Desktop development with C++"^)
        echo         rustup default stable-x86_64-pc-windows-msvc
        goto :prebuilt_hint
    )
)

echo.
echo Dang bien dich ban release ^(lan dau co the mat vai phut^)...
cargo build --release --workspace
if errorlevel 1 (
    echo.
    echo [LOI] Bien dich that bai. Xem thong bao loi o tren.
    echo       Neu bao thieu link.exe: cai "Visual Studio Build Tools" voi workload "Desktop development with C++".
    goto :prebuilt_hint
)

if not exist "target\release\rwp-player.exe" goto :missing
if not exist "target\release\rwp-studio.exe" goto :missing

echo.
echo Xong. Dang mo rwp-studio.exe ^(rwp-player.exe se tu chay ngam^)...
start "" "%~dp0target\release\rwp-studio.exe"
exit /b 0

:missing
echo [LOI] Khong thay rwp-player.exe / rwp-studio.exe trong target\release.
pause
exit /b 1

:prebuilt_hint
echo.
echo Chay thu ngay khong can build: da co ban dung san trong thu muc prebuilt\
echo   Start-Process .\prebuilt\rwp-studio.exe
pause
exit /b 1
