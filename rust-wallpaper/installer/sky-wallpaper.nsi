; Trình cài đặt Sky Wallpaper 1.2.6 (cài theo người dùng, không cần quyền admin).
; Dựng: makensis -DBIN=<thư mục chứa rwp-*.exe> -DICON=<sky.ico> -DOUT=<tệp setup.exe> sky-wallpaper.nsi
Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true

!define APP "Sky Wallpaper"
!define VER "1.2.6"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\SkyWallpaper"
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUNVAL "RustWallpaperPlayer"   ; trùng RUN_VALUE trong rwp-studio/src/sys.rs

Name "${APP}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Sky Wallpaper"
InstallDirRegKey HKCU "Software\SkyWallpaper" "InstallDir"

VIProductVersion "1.2.6.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileVersion" "${VER}"
VIAddVersionKey "ProductVersion" "${VER}"
VIAddVersionKey "FileDescription" "${APP} setup"
VIAddVersionKey "LegalCopyright" "MIT"

!include "MUI2.nsh"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_LANGDLL_REGISTRY_ROOT HKCU
!define MUI_LANGDLL_REGISTRY_KEY "Software\SkyWallpaper"
!define MUI_LANGDLL_REGISTRY_VALUENAME "InstallerLanguage"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchApp
!define MUI_FINISHPAGE_RUN_TEXT "$(STR_RUN)"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "Hindi"
!insertmacro MUI_LANGUAGE "Arabic"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "German"
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "Indonesian"
!insertmacro MUI_LANGUAGE "Turkish"
!insertmacro MUI_LANGUAGE "Italian"
!insertmacro MUI_LANGUAGE "Vietnamese"

LangString STR_DESKTOP ${LANG_ENGLISH} "Desktop shortcut"
LangString STR_RUN ${LANG_ENGLISH} "Run Sky Wallpaper"
LangString STR_ASKDATA ${LANG_ENGLISH} "Also delete all converted wallpapers and settings?"
LangString STR_DESKTOP ${LANG_SIMPCHINESE} "桌面快捷方式"
LangString STR_RUN ${LANG_SIMPCHINESE} "运行 Sky Wallpaper"
LangString STR_ASKDATA ${LANG_SIMPCHINESE} "是否同时删除所有已转换的壁纸和设置？"
LangString STR_DESKTOP ${LANG_SPANISH} "Acceso directo en el escritorio"
LangString STR_RUN ${LANG_SPANISH} "Ejecutar Sky Wallpaper"
LangString STR_ASKDATA ${LANG_SPANISH} "¿Eliminar también todos los fondos convertidos y la configuración?"
LangString STR_DESKTOP ${LANG_HINDI} "डेस्कटॉप शॉर्टकट"
LangString STR_RUN ${LANG_HINDI} "Sky Wallpaper चलाएँ"
LangString STR_ASKDATA ${LANG_HINDI} "क्या सभी रूपांतरित वॉलपेपर और सेटिंग भी हटानी हैं?"
LangString STR_DESKTOP ${LANG_ARABIC} "اختصار على سطح المكتب"
LangString STR_RUN ${LANG_ARABIC} "تشغيل Sky Wallpaper"
LangString STR_ASKDATA ${LANG_ARABIC} "هل تريد أيضًا حذف جميع الخلفيات المحوّلة والإعدادات؟"
LangString STR_DESKTOP ${LANG_FRENCH} "Raccourci sur le Bureau"
LangString STR_RUN ${LANG_FRENCH} "Lancer Sky Wallpaper"
LangString STR_ASKDATA ${LANG_FRENCH} "Supprimer aussi tous les fonds d'écran convertis et les paramètres ?"
LangString STR_DESKTOP ${LANG_PORTUGUESEBR} "Atalho na área de trabalho"
LangString STR_RUN ${LANG_PORTUGUESEBR} "Executar o Sky Wallpaper"
LangString STR_ASKDATA ${LANG_PORTUGUESEBR} "Excluir também todos os papéis de parede convertidos e as configurações?"
LangString STR_DESKTOP ${LANG_RUSSIAN} "Ярлык на рабочем столе"
LangString STR_RUN ${LANG_RUSSIAN} "Запустить Sky Wallpaper"
LangString STR_ASKDATA ${LANG_RUSSIAN} "Удалить также все преобразованные обои и настройки?"
LangString STR_DESKTOP ${LANG_JAPANESE} "デスクトップ ショートカット"
LangString STR_RUN ${LANG_JAPANESE} "Sky Wallpaper を起動"
LangString STR_ASKDATA ${LANG_JAPANESE} "変換済みのすべての壁紙と設定も削除しますか？"
LangString STR_DESKTOP ${LANG_GERMAN} "Desktop-Verknüpfung"
LangString STR_RUN ${LANG_GERMAN} "Sky Wallpaper starten"
LangString STR_ASKDATA ${LANG_GERMAN} "Auch alle konvertierten Hintergründe und Einstellungen löschen?"
LangString STR_DESKTOP ${LANG_KOREAN} "바탕 화면 바로 가기"
LangString STR_RUN ${LANG_KOREAN} "Sky Wallpaper 실행"
LangString STR_ASKDATA ${LANG_KOREAN} "변환된 모든 배경화면과 설정도 삭제할까요?"
LangString STR_DESKTOP ${LANG_INDONESIAN} "Pintasan desktop"
LangString STR_RUN ${LANG_INDONESIAN} "Jalankan Sky Wallpaper"
LangString STR_ASKDATA ${LANG_INDONESIAN} "Hapus juga semua wallpaper hasil konversi dan pengaturan?"
LangString STR_DESKTOP ${LANG_TURKISH} "Masaüstü kısayolu"
LangString STR_RUN ${LANG_TURKISH} "Sky Wallpaper'ı çalıştır"
LangString STR_ASKDATA ${LANG_TURKISH} "Dönüştürülen tüm duvar kağıtları ve ayarlar da silinsin mi?"
LangString STR_DESKTOP ${LANG_ITALIAN} "Collegamento sul desktop"
LangString STR_RUN ${LANG_ITALIAN} "Avvia Sky Wallpaper"
LangString STR_ASKDATA ${LANG_ITALIAN} "Eliminare anche tutti gli sfondi convertiti e le impostazioni?"
LangString STR_DESKTOP ${LANG_VIETNAMESE} "Lối tắt trên màn hình nền"
LangString STR_RUN ${LANG_VIETNAMESE} "Chạy Sky Wallpaper"
LangString STR_ASKDATA ${LANG_VIETNAMESE} "Xóa luôn tất cả hình nền đã chuyển đổi và cài đặt?"

Function .onInit
  !insertmacro MUI_LANGDLL_DISPLAY
FunctionEnd

Function un.onInit
  !insertmacro MUI_UNGETLANGUAGE
FunctionEnd

; Cập nhật từ trong app chạy /S: cài xong thì mở lại Studio.
Function .onInstSuccess
  IfSilent 0 +2
  Exec '"$INSTDIR\rwp-studio.exe"'
FunctionEnd

Function LaunchApp
  Exec '"$INSTDIR\rwp-studio.exe"'
FunctionEnd

; Ghi mã ngôn ngữ đã chọn vào settings.json (chỉ khi chưa có tệp) để Studio mở đúng ngôn ngữ.
Function WriteLang
  IfFileExists "$LOCALAPPDATA\RustWallpaper\settings.json" done
  StrCpy $1 "en"
  StrCmp $LANGUAGE 1033 0 +2
  StrCpy $1 "en"
  StrCmp $LANGUAGE 2052 0 +2
  StrCpy $1 "zh"
  StrCmp $LANGUAGE 1034 0 +2
  StrCpy $1 "es"
  StrCmp $LANGUAGE 1081 0 +2
  StrCpy $1 "hi"
  StrCmp $LANGUAGE 1025 0 +2
  StrCpy $1 "ar"
  StrCmp $LANGUAGE 1036 0 +2
  StrCpy $1 "fr"
  StrCmp $LANGUAGE 1046 0 +2
  StrCpy $1 "pt"
  StrCmp $LANGUAGE 1049 0 +2
  StrCpy $1 "ru"
  StrCmp $LANGUAGE 1041 0 +2
  StrCpy $1 "ja"
  StrCmp $LANGUAGE 1031 0 +2
  StrCpy $1 "de"
  StrCmp $LANGUAGE 1042 0 +2
  StrCpy $1 "ko"
  StrCmp $LANGUAGE 1057 0 +2
  StrCpy $1 "id"
  StrCmp $LANGUAGE 1055 0 +2
  StrCpy $1 "tr"
  StrCmp $LANGUAGE 1040 0 +2
  StrCpy $1 "it"
  StrCmp $LANGUAGE 1066 0 +2
  StrCpy $1 "vi"
  CreateDirectory "$LOCALAPPDATA\RustWallpaper"
  FileOpen $0 "$LOCALAPPDATA\RustWallpaper\settings.json" w
  FileWrite $0 '{"language":"$1"}'
  FileClose $0
  done:
FunctionEnd

Section "${APP}" SecMain
  SectionIn RO
  nsExec::Exec 'taskkill /F /IM rwp-studio.exe'
  nsExec::Exec 'taskkill /F /IM rwp-switcher.exe'
  nsExec::Exec 'taskkill /F /IM rwp-player.exe'
  Sleep 400
  SetOutPath "$INSTDIR"
  File "${BIN}\\rwp-studio.exe"
  File "${BIN}\\rwp-switcher.exe"
  File "${BIN}\\rwp-player.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\rwp-studio.exe"
  WriteRegStr HKCU "Software\SkyWallpaper" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VER}"
  WriteRegStr HKCU "${UNKEY}" "Publisher" "${APP}"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\rwp-studio.exe"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
  Call WriteLang
SectionEnd

Section "$(STR_DESKTOP)" SecDesktop
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\rwp-studio.exe"
SectionEnd

; Báo Windows nạp lại icon, nếu không lối tắt có thể vẫn hiện logo cũ.
Section "-RefreshIcons"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Section "Uninstall"
  nsExec::Exec 'taskkill /F /IM rwp-studio.exe'
  nsExec::Exec 'taskkill /F /IM rwp-switcher.exe'
  nsExec::Exec 'taskkill /F /IM rwp-player.exe'
  Sleep 400
  DeleteRegValue HKCU "${RUNKEY}" "${RUNVAL}"
  Delete "$INSTDIR\rwp-studio.exe"
  Delete "$INSTDIR\rwp-switcher.exe"
  Delete "$INSTDIR\rwp-player.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegKey HKCU "${UNKEY}"
  DeleteRegKey HKCU "Software\SkyWallpaper"
  IfSilent +3
  MessageBox MB_YESNO|MB_ICONQUESTION "$(STR_ASKDATA)" IDNO +2
  RMDir /r "$LOCALAPPDATA\RustWallpaper"
SectionEnd

