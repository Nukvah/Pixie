; Pixie installer for Windows (NSIS 3). Built by packaging/build.ps1, which passes:
;   /DVERSION=1.0.0  /DDIST=path\to\folder-with-pixie.exe-and-pixie-indexer.exe
;   /DOUTFILE=path\to\Pixie-1.0.0-setup-x64.exe  [/DLICENSES=path\to\THIRD-PARTY-LICENSES.txt]
;
; Pixie's updater runs it as `setup.exe /S /RELAUNCH`: silent, and Pixie is started again
; once the files are in place.
;
; For the whole computer, as administrator: the indexer service runs as SYSTEM, so its program
; must sit where ordinary users can't change it. Everything goes in C:\Program Files\Pixie,
; which is where `pixie-indexer install` has always put the service. Pixie itself never runs
; as administrator: it is started through Explorer, which starts it as the signed-in user.
; "Start Pixie when I sign in" is the same HKCU Run value Pixie's Settings writes
; (crates/pixie/src/autostart.rs), so either one can change it.

Unicode true
ManifestDPIAware true
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "VERSION is not set"
!endif
!ifndef DIST
  !error "DIST is not set"
!endif

!define APP "Pixie"
!define EXE "pixie.exe"
!define INDEXER "pixie-indexer.exe"
!define SERVICE "PixieIndexer"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Pixie"
!define APP_KEY "Software\Pixie"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\Pixie"
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APP} setup"
VIAddVersionKey "LegalCopyright" "Copyright 2026 xzpy"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "Sections.nsh"

!define MUI_ICON "pixie.ico"
!define MUI_UNICON "pixie.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC

!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start Pixie"
!define MUI_FINISHPAGE_RUN_FUNCTION StartPixie

!define MUI_COMPONENTSPAGE_TEXT_TOP "Pixie goes in $INSTDIR. Press Alt+Space in any app to open it."
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!define MUI_COMPONENTSPAGE_TEXT_TOP "Tick the box below to also remove your settings, your hotkey and the list of things you open often."
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; ---- Helpers ----

; Ask a running Pixie to quit and wait until it has (`pixie --quit`, crates/pixie/src/instance.rs).
; The new program in $PLUGINSDIR does the asking, so this also works for a Pixie run from
; elsewhere.
!macro QuitRunning EXE_PATH
  nsExec::Exec '"${EXE_PATH}" --quit'
  Pop $0
!macroend

; A file may still be held for a moment after its program let go of it: wait until it can be
; written, up to 15 s.
!macro WaitWritable FILE
  StrCpy $1 0
  ${Do}
    ClearErrors
    ${IfNot} ${FileExists} "${FILE}"
      ${Break}
    ${EndIf}
    FileOpen $0 "${FILE}" a
    ${IfNot} ${Errors}
      FileClose $0
      ${Break}
    ${EndIf}
    IntOp $1 $1 + 1
    ${If} $1 > 30
      ${Break}
    ${EndIf}
    Sleep 500
  ${Loop}
!macroend

; The indexer service is registered with Windows.
!macro ServiceExists OUT
  ClearErrors
  ReadRegStr ${OUT} HKLM "SYSTEM\CurrentControlSet\Services\${SERVICE}" "ImagePath"
  ${If} ${Errors}
    StrCpy ${OUT} ""
  ${EndIf}
!macroend

; Start Pixie as the signed-in user, not as administrator: Explorer starts what it is given
; with its own (ordinary) rights.
Function StartPixie
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\${EXE}"'
FunctionEnd

; ---- Install ----

Section "Pixie" SecApp
  SectionIn RO
  SetShellVarContext all
  InitPluginsDir
  File "/oname=$PLUGINSDIR\${EXE}" "${DIST}\${EXE}"
  !insertmacro QuitRunning "$PLUGINSDIR\${EXE}"
  !insertmacro WaitWritable "$INSTDIR\${EXE}"

  SetOutPath "$INSTDIR"
  File "/oname=${EXE}" "${DIST}\${EXE}"
  File "/oname=pixie.ico" "pixie.ico"
  File "/oname=NOTICE.txt" "..\..\NOTICE"
  File "/oname=LICENSE-MIT.txt" "..\..\LICENSE-MIT"
  File "/oname=LICENSE-APACHE.txt" "..\..\LICENSE-APACHE"
  !ifdef LICENSES
    File "/oname=THIRD-PARTY-LICENSES.txt" "${LICENSES}"
  !endif
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKLM "${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "${APP_KEY}" "Version" "${VERSION}"

  ; Settings > Apps > Installed apps.
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "Publisher" "Pixie contributors"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayIcon" '"$INSTDIR\pixie.ico"'
  WriteRegStr HKLM "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKLM "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/Nukvah/Pixie"
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoRepair" 1

  ; A "start when I sign in" entry from a Pixie run elsewhere would start the old program.
  ReadRegStr $0 HKCU "${RUN_KEY}" "${APP}"
  ${If} $0 != ""
    WriteRegStr HKCU "${RUN_KEY}" "${APP}" '"$INSTDIR\${EXE}" --background'
  ${EndIf}
SectionEnd

Section "Whole-drive file search (Pixie Indexer service)" SecService
  ; `install` stops the running service, copies itself to $INSTDIR, registers the service if
  ; needed and starts it (crates/pixie-indexer/src/service.rs).
  File "/oname=$PLUGINSDIR\${INDEXER}" "${DIST}\${INDEXER}"
  DetailPrint "Installing the Pixie Indexer service…"
  nsExec::ExecToLog '"$PLUGINSDIR\${INDEXER}" install'
  Pop $0
  ${If} $0 != 0
    DetailPrint "The indexer service didn't start (code $0). See C:\ProgramData\Pixie\indexer.log."
    MessageBox MB_OK|MB_ICONEXCLAMATION "The Pixie Indexer service didn't start, so Pixie will search only your home folder.$\r$\n$\r$\nThe log is in C:\ProgramData\Pixie\indexer.log." /SD IDOK
  ${EndIf}
SectionEnd

Section "Start menu shortcut" SecStartMenu
  SetShellVarContext all
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\pixie.ico" 0
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  SetShellVarContext all
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\pixie.ico" 0
SectionEnd

Section "Start Pixie when I sign in" SecAutostart
  ; Hidden at sign-in; Pixie waits for the hotkey. For the user who runs the installer.
  WriteRegStr HKCU "${RUN_KEY}" "${APP}" '"$INSTDIR\${EXE}" --background'
SectionEnd

Section "-Done"
  ; Service left out this time: remove one installed earlier, so no old copy keeps running.
  ${IfNot} ${SectionIsSelected} ${SecService}
    !insertmacro ServiceExists $0
    ${If} $0 != ""
    ${AndIf} ${FileExists} "$INSTDIR\${INDEXER}"
      CopyFiles /SILENT "$INSTDIR\${INDEXER}" "$PLUGINSDIR\old-${INDEXER}"
      nsExec::ExecToLog '"$PLUGINSDIR\old-${INDEXER}" uninstall'
      Pop $0
    ${EndIf}
  ${EndIf}

  ; Size in KB, for the list of installed apps.
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "EstimatedSize" "$0"

  ; An update from inside Pixie: start it again.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RELAUNCH" $1
  ${IfNot} ${Errors}
    Call StartPixie
  ${EndIf}
SectionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "Pixie needs 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  SetShellVarContext all

  ; A silent run (the updater) keeps things as they are: the service if it is installed,
  ; the shortcuts that exist, and start-up as it is set (the Pixie section repoints it).
  ${If} ${Silent}
    !insertmacro ServiceExists $0
    ${If} $0 == ""
      !insertmacro UnselectSection ${SecService}
    ${EndIf}
    ${IfNot} ${FileExists} "$SMPROGRAMS\${APP}.lnk"
      !insertmacro UnselectSection ${SecStartMenu}
    ${EndIf}
    ${If} ${FileExists} "$DESKTOP\${APP}.lnk"
      !insertmacro SelectSection ${SecDesktop}
    ${EndIf}
    !insertmacro UnselectSection ${SecAutostart}
  ${EndIf}
FunctionEnd

; ---- Uninstall ----

Function un.onInit
  SetRegView 64
FunctionEnd

Section "un.Pixie" UnSecApp
  SectionIn RO
  SetShellVarContext all
  !insertmacro QuitRunning "$INSTDIR\${EXE}"

  ; Run a copy, so the service's own program can be deleted.
  ${If} ${FileExists} "$INSTDIR\${INDEXER}"
    InitPluginsDir
    CopyFiles /SILENT "$INSTDIR\${INDEXER}" "$PLUGINSDIR\${INDEXER}"
    nsExec::ExecToLog '"$PLUGINSDIR\${INDEXER}" uninstall'
    Pop $0
  ${EndIf}

  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"

  ; Start-up entry: only one that points at this Pixie.
  ReadRegStr $0 HKCU "${RUN_KEY}" "${APP}"
  ${If} $0 == '"$INSTDIR\${EXE}" --background'
    DeleteRegValue HKCU "${RUN_KEY}" "${APP}"
  ${EndIf}
  DeleteRegKey HKLM "${APP_KEY}"
  DeleteRegKey HKLM "${UNINSTALL_KEY}"

  ; The saved index and the indexer's log (C:\ProgramData\Pixie: $APPDATA for all users).
  RMDir /r "$APPDATA\Pixie"

  !insertmacro WaitWritable "$INSTDIR\${EXE}"
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\${INDEXER}"
  Delete "$INSTDIR\pixie.ico"
  Delete "$INSTDIR\NOTICE.txt"
  Delete "$INSTDIR\LICENSE-MIT.txt"
  Delete "$INSTDIR\LICENSE-APACHE.txt"
  Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ; Downloaded updates of the user who uninstalls.
  SetShellVarContext current
  RMDir /r "$LOCALAPPDATA\pixie\updates"
  RMDir "$LOCALAPPDATA\pixie"
SectionEnd

Section /o "un.Settings and history" UnSecState
  ; config.txt (hotkey, theme), history.tsv and update.txt of the user who uninstalls.
  SetShellVarContext current
  RMDir /r "$APPDATA\pixie"
SectionEnd
