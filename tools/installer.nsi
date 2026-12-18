Unicode true
!include "MUI2.nsh"
Name "Rusth"
OutFile "${OUTPUT_FILE}"
!define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rusth"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Rusth"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Rusth Setup"
VIAddVersionKey "LegalCopyright" "Rusth contributors"
InstallDir "$LOCALAPPDATA\Programs\Rusth"
InstallDirRegKey HKCU "${UninstallKey}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\rusth.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
Section "Rusth"
  SetShellVarContext current
  ; Rusth's MCP bridge is commonly kept alive by an AI client between calls.
  ; Windows keeps the executable image open while it is running, so release
  ; upgrades cannot replace it until the old process has exited. Match the
  ; selected installation directory so a portable copy in another directory
  ; is left untouched.
  System::Call 'kernel32::SetEnvironmentVariable(t, t) i ("RUSTH_INSTALL_DIR", "$INSTDIR")'
  SetOutPath "$PLUGINSDIR"
  File "stop-rusth-processes.ps1"
  nsExec::Exec '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\stop-rusth-processes.ps1"'
  Pop $0
  Sleep 500
  SetOutPath "$INSTDIR"
  !include "${INSTALL_LIST}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Rusth.lnk" "$INSTDIR\rusth.exe"
  WriteRegStr HKCU "${UninstallKey}" "DisplayName" "Rusth"
  WriteRegStr HKCU "${UninstallKey}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UninstallKey}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UninstallKey}" "DisplayIcon" "$INSTDIR\rusth.exe"
  WriteRegStr HKCU "${UninstallKey}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UninstallKey}" "NoModify" 1
  WriteRegDWORD HKCU "${UninstallKey}" "NoRepair" 1
SectionEnd
Section "Uninstall"
  SetShellVarContext current
  Delete "$SMPROGRAMS\Rusth.lnk"
  !include "${UNINSTALL_LIST}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UninstallKey}"
SectionEnd
