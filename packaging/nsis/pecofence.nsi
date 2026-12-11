; PecoFence Per-User NSIS Installer (no UAC elevation required).
; Built by scripts/packaging/make-nsis.ps1 from the verified package_desktop.py stage-nsis payload.

Unicode True
!include "MUI2.nsh"
!include "FileFunc.nsh"

!ifndef PRODUCT_VERSION
  !error "PRODUCT_VERSION must be defined (e.g. /DPRODUCT_VERSION=0.0.7)"
!endif
!ifndef STAGE_DIR
  !error "STAGE_DIR must be defined"
!endif
!ifndef OUT_FILE
  !error "OUT_FILE must be defined"
!endif

!define PRODUCT_NAME "PecoFence"
!define PRODUCT_PUBLISHER "Tinnci"
!define PRODUCT_URL "https://github.com/Tinnci/PecoFence"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_NAME}"
!define APP_REG_KEY "Software\${PRODUCT_NAME}"
!define STARTMENU_DIR "$SMPROGRAMS\${PRODUCT_NAME}"

Name "${PRODUCT_NAME} ${PRODUCT_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\${PRODUCT_NAME}"
InstallDirRegKey HKCU "${APP_REG_KEY}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUnInstDetails show

; Modern UI configuration
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\pecofence.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${PRODUCT_NAME}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "TradChinese"
!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "German"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "Russian"

!macro StopRunningApp
  IfFileExists "$INSTDIR\pecofence-cli.exe" 0 +4
    DetailPrint "Stopping running ${PRODUCT_NAME}..."
    nsExec::ExecToLog '"$INSTDIR\pecofence-cli.exe" quit'
    Sleep 800
!macroend

Section "Install"
  SetOutPath "$INSTDIR"

  ; Gracefully stop any running instance before replacing binaries.
  !insertmacro StopRunningApp

  ; Copy the entire verified self-contained payload (binaries, WinAppSDK runtime, notices).
  File /r "${STAGE_DIR}\*.*"

  ; Record install location & write uninstaller.
  WriteRegStr HKCU "${APP_REG_KEY}" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; Start Menu shortcuts.
  CreateDirectory "${STARTMENU_DIR}"
  CreateShortcut "${STARTMENU_DIR}\${PRODUCT_NAME}.lnk" "$INSTDIR\pecofence.exe" "" "$INSTDIR\pecofence.exe" 0
  CreateShortcut "${STARTMENU_DIR}\Uninstall ${PRODUCT_NAME}.lnk" "$INSTDIR\Uninstall.exe" "" "$INSTDIR\Uninstall.exe" 0

  ; Register in Windows Apps & Features (HKCU, per-user).
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${PRODUCT_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${PRODUCT_VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${PRODUCT_PUBLISHER}"
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "${PRODUCT_URL}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\pecofence.exe,0"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Uninstall"
  !insertmacro StopRunningApp

  ; Remove Start Menu shortcuts.
  Delete "${STARTMENU_DIR}\${PRODUCT_NAME}.lnk"
  Delete "${STARTMENU_DIR}\Uninstall ${PRODUCT_NAME}.lnk"
  RMDir "${STARTMENU_DIR}"

  ; Remove installed files (user config in %APPDATA%\PecoFence is preserved).
  RMDir /r "$INSTDIR"

  ; Remove registry entries.
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "${APP_REG_KEY}"
SectionEnd
