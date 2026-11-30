Unicode True
!include "MUI2.nsh"
!include "FileFunc.nsh"
!ifndef VERSION
  !define VERSION "0.1.1"
!endif

Name "TrayPilot"
OutFile "..\target\release\TrayPilot-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\TrayPilot"
RequestExecutionLevel user
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "TrayPilot"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "TrayPilot per-user installer"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 TrayPilot contributors"

!define MUI_ICON "..\assets\traypilot.ico"
!define MUI_UNICON "..\assets\traypilot.ico"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var UpdateMode
Function .onInit
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  IfErrors +2 0
    StrCpy $UpdateMode "yes"
  ; Updates must use the existing installation directory.
  ReadRegStr $2 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "InstallLocation"
  StrCmp $2 "" +2 0
    StrCpy $INSTDIR $2
  StrCpy $3 0
  wait_for_exit:
    System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\powershell-rust-0.1") p.r0'
    StrCmp $0 0 ready
    System::Call 'kernel32::CloseHandle(p r0)'
    IntOp $3 $3 + 1
    IntCmp $3 60 blocked 0 blocked
    Sleep 500
    Goto wait_for_exit
  blocked:
    MessageBox MB_OK|MB_ICONEXCLAMATION "Quit TrayPilot (or the earlier powershell-rust app) from its tray menu before installing."
    SetErrorLevel 1
    Abort
  ready:
FunctionEnd

Section "Application"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "..\target\release\traypilot.exe"
  Delete "$INSTDIR\powershell-rust.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\powershell-rust\powershell-rust.lnk"
  RMDir "$SMPROGRAMS\powershell-rust"
  CreateDirectory "$SMPROGRAMS\TrayPilot"
  CreateShortcut "$SMPROGRAMS\TrayPilot\TrayPilot.lnk" "$INSTDIR\traypilot.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "DisplayName" "TrayPilot"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "DisplayIcon" "$INSTDIR\traypilot.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "UninstallString" '$\"$INSTDIR\uninstall.exe$\"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust" "NoRepair" 1
SectionEnd

Function .onInstSuccess
  StrCmp $UpdateMode "yes" 0 normal_start
    Exec '$\"$INSTDIR\traypilot.exe$\" --resume'
    Return
  normal_start:
    Exec '$\"$INSTDIR\traypilot.exe$\"'
FunctionEnd

Function un.onInit
  System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\powershell-rust-0.1") p.r0'
  StrCmp $0 0 done
    System::Call 'kernel32::CloseHandle(p r0)'
    MessageBox MB_OK|MB_ICONEXCLAMATION "Quit TrayPilot from its tray menu before uninstalling."
    Abort
  done:
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "powershell-rust"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "TrayPilot"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\powershell-rust"
  Delete "$SMPROGRAMS\TrayPilot\TrayPilot.lnk"
  RMDir "$SMPROGRAMS\TrayPilot"
  Delete "$INSTDIR\traypilot.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  ; Keep user settings and logs for reinstall; never touch database data directories.
SectionEnd
