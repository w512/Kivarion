; Installs for the current user, without administrator rights. The folder, the
; names and the registry key are those of Kivarion 1.8, so that this version
; takes its place. Settings and databases are never touched.
; Paths have backslashes: the compiler on Windows finds no files with others.
Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Kivarion"
Name "Kivarion"
OutFile "${ROOT}\target\dist\Kivarion-${VERSION}-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Kivarion"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Kivarion"
VIAddVersionKey "FileDescription" "Kivarion Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 Nick Blokhin"
!define MUI_ICON "${ROOT}\crates\kivarion-desktop\assets\icon.ico"
!define MUI_UNICON "${ROOT}\crates\kivarion-desktop\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\Kivarion.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Windows does not let a running program be written to. It is not ended from
; here: it may hold changes that are not saved yet.
!macro WaitForExit
    ${Do}
        ${IfNot} ${FileExists} "$INSTDIR\Kivarion.exe"
            ${Break}
        ${EndIf}
        ClearErrors
        FileOpen $0 "$INSTDIR\Kivarion.exe" a
        ${IfNot} ${Errors}
            FileClose $0
            ${Break}
        ${EndIf}
        ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Kivarion is open. Quit it, then choose Retry." /SD IDCANCEL IDCANCEL`
            SetErrorLevel 2
            Quit
        ${EndIf}
    ${Loop}
!macroend

Section "Kivarion"
    !insertmacro WaitForExit
    SetOutPath "$INSTDIR"
    File "/oname=Kivarion.exe" "${ROOT}\target\release\kivarion-desktop.exe"
    File "${ROOT}\target\Licenses.json"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Kivarion.lnk" "$INSTDIR\Kivarion.exe"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Kivarion"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\Kivarion.exe"
    WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Nick Blokhin"
    WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/w512/Kivarion"
    WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" '"$INSTDIR"'
    WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
    SectionGetSize 0 $0
    WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section "Uninstall"
    !insertmacro WaitForExit
    Delete "$SMPROGRAMS\Kivarion.lnk"
    ; Made by the installer of 1.8, if it was asked to.
    Delete "$DESKTOP\Kivarion.lnk"
    Delete "$INSTDIR\Kivarion.exe"
    Delete "$INSTDIR\Licenses.json"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${UNINSTALL}"
    DeleteRegKey HKCU "Software\blokhin\Kivarion"
    DeleteRegKey /ifempty HKCU "Software\blokhin"
SectionEnd
