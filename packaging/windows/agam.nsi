; Agam per-user Windows NSIS installer (zero UAC elevation required)
; Invoke via scripts/release-windows.ps1 or:
;   makensis /DVERSION=0.1.0 /DSTAGE_DIR=target\release-stage\0.1.0 /DOUT_FILE=target\release-dist\0.1.0\Agam-0.1.0-win64-setup.exe packaging\windows\agam.nsi

!ifndef VERSION
  !define VERSION "1.3.2"
!endif
!ifndef STAGE_DIR
  !error "STAGE_DIR must be defined"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "Agam-${VERSION}-win64-setup.exe"
!endif

!define APP_NAME "Agam"
!define APP_PUBLISHER "Agam Contributors"
!define APP_EXE "agam.exe"
!define CLI_EXE "agam-cli.exe"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Agam"

Unicode True
RequestExecutionLevel user
SetCompressor /SOLID lzma

Name "${APP_NAME} ${VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\Agam"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
BrandingText "${APP_NAME} ${VERSION} — Local-first voice dictation"

!include "MUI2.nsh"

!define MUI_ICON "${STAGE_DIR}\agam.ico"
!define MUI_UNICON "${STAGE_DIR}\agam.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${STAGE_DIR}\LICENSE-MIT"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "Agam Desktop & CLI" SecMain
  SectionIn RO

  ; Gracefully ask any running Agam instance to exit explicitly via its hidden
  ; top-level lifecycle window (WM_CLOSE on AgamLifecycleWindow bypasses hide-to-tray).
  FindWindow $0 "AgamLifecycleWindow" ""
  StrCmp $0 0 agam_exited
  SendMessage $0 0x0010 0 0 /TIMEOUT=1000
  StrCpy $1 0
  wait_agam_exit:
    Sleep 250
    IntOp $1 $1 + 1
    FindWindow $0 "AgamLifecycleWindow" ""
    StrCmp $0 0 agam_exited
    IntCmp $1 20 agam_force_kill wait_agam_exit agam_force_kill
  agam_force_kill:
    ExecWait 'taskkill /IM "${APP_EXE}" /F'
    Sleep 500
  agam_exited:

  SetOutPath "$INSTDIR"

  ; Explicit allowlist of shipped artifacts (never glob arbitrary dirs)
  File "${STAGE_DIR}\${APP_EXE}"
  File "${STAGE_DIR}\${CLI_EXE}"
  File "${STAGE_DIR}\agam.ico"
  File "${STAGE_DIR}\LICENSE-MIT"
  File "${STAGE_DIR}\LICENSE-APACHE"
  File "${STAGE_DIR}\OFL.txt"
  File "${STAGE_DIR}\THIRD_PARTY_NOTICES.md"
  File "${STAGE_DIR}\PRIVACY.md"

  ; Start Menu & Desktop shortcuts (SetOutPath sets "Start in" working dir to $INSTDIR)
  SetOutPath "$INSTDIR"
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\agam.ico" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\agam.ico" 0
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\agam.ico" 0

  ; Write uninstaller
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Add/Remove Programs (HKCU per-user)
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\agam.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  ; Gracefully ask any running Agam instance to exit explicitly via its hidden
  ; top-level lifecycle window before deleting binaries/assets (so uninstall works
  ; cleanly even when Agam is parked in the system tray).
  FindWindow $0 "AgamLifecycleWindow" ""
  StrCmp $0 0 un_agam_exited
  SendMessage $0 0x0010 0 0 /TIMEOUT=1000
  StrCpy $1 0
  un_wait_agam_exit:
    Sleep 250
    IntOp $1 $1 + 1
    FindWindow $0 "AgamLifecycleWindow" ""
    StrCmp $0 0 un_agam_exited
    IntCmp $1 20 un_agam_force_kill un_wait_agam_exit un_agam_force_kill
  un_agam_force_kill:
    ExecWait 'taskkill /IM "${APP_EXE}" /F'
    Sleep 500
  un_agam_exited:

  ; Remove binaries, docs, and shortcuts only.
  ; User data under %APPDATA%\agam and %LOCALAPPDATA%\agam is intentionally preserved on uninstall/upgrade.
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  Delete "$DESKTOP\${APP_NAME}.lnk"

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\${CLI_EXE}"
  Delete "$INSTDIR\agam.ico"
  Delete "$INSTDIR\LICENSE-MIT"
  Delete "$INSTDIR\LICENSE-APACHE"
  Delete "$INSTDIR\OFL.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\PRIVACY.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
