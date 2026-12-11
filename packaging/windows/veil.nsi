; Veil GPUI, per-user x64. No elevation, WebView bootstrap or settings migration.
Unicode true
RequestExecutionLevel user
ManifestDPIAware true
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!define EXE "veil-desktop.exe"
!define ICON "..\..\crates\veil-platform\icons\dark.ico"
Name "Veil"
OutFile "${OUTPUT}"
Icon "${ICON}"
UninstallIcon "${ICON}"
!ifndef PREVIEW_ID
  SetCompressor /SOLID lzma
!endif
VIProductVersion "${NUMERIC_VERSION}.0"
VIAddVersionKey "ProductName" "Veil"
VIAddVersionKey "FileDescription" "Veil setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Veil contributors"

; Acceptance compiles the same sections with all shell writes redirected.
!ifdef PREVIEW_ID
  !define ROOT "Software\VeilPackagingPreview\${PREVIEW_ID}"
  !define CUSTOM "$TEMP\VeilPackagingPreview-${PREVIEW_ID}\Custom Veil"
  !define WAIT_TICKS 4
  !define SHORTCUT "$INSTDIR\Veil.lnk"
  InstallDir "$TEMP\VeilPackagingPreview-${PREVIEW_ID}\Veil"
  SetCompress off
!else
  !if "${VERSION}" == "0.0.0"
    !error "Unversioned builds must use the isolated preview."
  !endif
  !define ROOT "Software"
  !define WAIT_TICKS 120
  !define SHORTCUT "$SMPROGRAMS\Veil.lnk"
  InstallDir "$LOCALAPPDATA\Veil"
!endif

!define LOCATION "${ROOT}\veil\Veil"
!define ARP "${ROOT}\Microsoft\Windows\CurrentVersion\Uninstall\Veil"
!define RUN "${ROOT}\Microsoft\Windows\CurrentVersion\Run"
!define CLASSES "${ROOT}\Classes"
!define SCHEME "${CLASSES}\veil"
!define MARKDOWN "${CLASSES}\dev.veil.desktop.Markdown"
!define APP "${CLASSES}\Applications\${EXE}"
!define OPENWITH "${CLASSES}\.md\OpenWithProgids"
!define COMMAND '"$INSTDIR\${EXE}" "%1"'
!define ICONVALUE '"$INSTDIR\${EXE}",0'
InstallDirRegKey HKCU "${LOCATION}" ""
!ifndef PREVIEW_ID
  Page directory
!endif
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
Var Restart

Function .onInit
  ${IfNot} ${RunningX64}
    SetErrorLevel 1
    Abort
  ${EndIf}
  SetRegView 64
  SetShellVarContext current
  !ifdef PREVIEW_ID
    ; A command-line /D override must never redirect a preview into a real install.
    StrCpy $INSTDIR "$TEMP\VeilPackagingPreview-${PREVIEW_ID}\Veil"
  !endif
  ${GetParameters} $0
  ; Tauri's passive updater passes /P /UPDATE /R /ARGS [old arguments].
  ; Never execute forwarded arguments.
  ${GetOptions} $0 "/P" $1
  ${IfNot} ${Errors}
    SetSilent silent
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    ReadRegStr $2 HKCU "${LOCATION}" ""
    ${If} $2 == ""
      SetErrorLevel 2
      Abort
    ${EndIf}
    !ifdef PREVIEW_ID
      ${If} $2 != $INSTDIR
      ${AndIf} $2 != "${CUSTOM}"
        SetErrorLevel 2
        Abort
      ${EndIf}
    !endif
    StrCpy $INSTDIR $2
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/R" $1
  ${IfNot} ${Errors}
    StrCpy $Restart "yes"
  ${EndIf}
FunctionEnd

; The updater initiates a graceful quit. Wait for the image to be released
; instead of killing a process that may still have unsaved documents.
!macro WaitForExit
  IfFileExists "$INSTDIR\${EXE}" 0 ready
  StrCpy $3 ${WAIT_TICKS}
  retry:
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\${EXE}", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r4'
    ${If} $4 != -1
      System::Call 'kernel32::CloseHandle(p r4)'
      Goto ready
    ${EndIf}
    Sleep 250
    IntOp $3 $3 - 1
    IntCmp $3 0 busy retry retry
  busy:
    IfSilent cancel
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Quit Veil from the system tray to continue." /SD IDCANCEL IDRETRY retry
  cancel:
    SetErrorLevel 32
    Abort
  ready:
!macroend

Section "Veil"
  SetOutPath "$INSTDIR"
  !insertmacro WaitForExit
  ; Extract on the destination volume. Never truncate the working copy
  ; if the download is damaged or there is not enough space to unpack it.
  ClearErrors
  StrCpy $5 ""
  StrCpy $6 ""
  GetTempFileName $5 "$INSTDIR"
  IfErrors failed
  GetTempFileName $6 "$INSTDIR"
  IfErrors failed
  File /oname=$5 "${BINARY}"
  IfErrors failed
  WriteUninstaller "$6"
  IfErrors failed
  ; MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH.
  System::Call 'kernel32::MoveFileExW(w r5, w "$INSTDIR\${EXE}", i 9) i.r7'
  IntCmp $7 0 failed
  System::Call 'kernel32::MoveFileExW(w r6, w "$INSTDIR\uninstall.exe", i 9) i.r7'
  IntCmp $7 0 failed
  ClearErrors
  WriteRegStr HKCU "${LOCATION}" "" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "MainBinaryName" "${EXE}"
  WriteRegStr HKCU "${ARP}" "DisplayName" "Veil"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" '"$INSTDIR\${EXE}"'
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "Publisher" "veil"
  WriteRegStr HKCU "${ARP}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" ${SIZE_KIB}
  CreateShortcut "${SHORTCUT}" "$INSTDIR\${EXE}"

  WriteRegStr HKCU "${SCHEME}" "" "URL:veil protocol"
  WriteRegStr HKCU "${SCHEME}" "URL Protocol" ""
  WriteRegStr HKCU "${SCHEME}\DefaultIcon" "" '${ICONVALUE}'
  WriteRegStr HKCU "${SCHEME}\shell\open\command" "" '${COMMAND}'
  ; Open With only. Do not change the default editor or UserChoice.
  WriteRegStr HKCU "${MARKDOWN}" "" "Markdown document"
  WriteRegStr HKCU "${MARKDOWN}\DefaultIcon" "" '${ICONVALUE}'
  WriteRegStr HKCU "${MARKDOWN}\shell\open" "FriendlyAppName" "Veil"
  WriteRegStr HKCU "${MARKDOWN}\shell\open\command" "" '${COMMAND}'
  WriteRegStr HKCU "${OPENWITH}" "dev.veil.desktop.Markdown" ""
  WriteRegStr HKCU "${APP}" "FriendlyAppName" "Veil"
  WriteRegStr HKCU "${APP}\SupportedTypes" ".md" ""
  WriteRegStr HKCU "${APP}\shell\open\command" "" '${COMMAND}'
  IfErrors failed
  !ifndef PREVIEW_ID
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
    ${If} $Restart == "yes"
      Exec '"$INSTDIR\${EXE}"'
    ${EndIf}
  !endif
  Goto done
  failed:
    ${If} $5 != ""
      Delete "$5"
    ${EndIf}
    ${If} $6 != ""
      Delete "$6"
    ${EndIf}
    SetErrorLevel 1
    Abort
  done:
SectionEnd

!ifdef PREVIEW_ID
Function un.onInit
  ${If} $INSTDIR != "$TEMP\VeilPackagingPreview-${PREVIEW_ID}\Veil"
  ${AndIf} $INSTDIR != "${CUSTOM}"
    SetErrorLevel 2
    Abort
  ${EndIf}
FunctionEnd
!endif

Section "Uninstall"
  SetRegView 64
  SetShellVarContext current
  !insertmacro WaitForExit
  ClearErrors
  Delete "$INSTDIR\${EXE}"
  ${If} ${Errors}
    SetErrorLevel 1
    Abort
  ${EndIf}
  ReadRegStr $0 HKCU "${RUN}" "Veil"
  ${If} $0 == '"$INSTDIR\${EXE}" --autostart'
    DeleteRegValue HKCU "${RUN}" "Veil"
  ${EndIf}
  ReadRegStr $0 HKCU "${SCHEME}\shell\open\command" ""
  ${If} $0 == '${COMMAND}'
    DeleteRegKey HKCU "${SCHEME}"
  ${EndIf}
  ReadRegStr $0 HKCU "${MARKDOWN}\shell\open\command" ""
  ${If} $0 == '${COMMAND}'
    DeleteRegValue HKCU "${OPENWITH}" "dev.veil.desktop.Markdown"
    DeleteRegKey HKCU "${MARKDOWN}"
  ${EndIf}
  ReadRegStr $0 HKCU "${APP}\shell\open\command" ""
  ${If} $0 == '${COMMAND}'
    DeleteRegKey HKCU "${APP}"
  ${EndIf}
  ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
  ${If} $0 == '"$INSTDIR"'
    DeleteRegKey HKCU "${ARP}"
    Delete "${SHORTCUT}"
  ${EndIf}
  ReadRegStr $0 HKCU "${LOCATION}" ""
  ${If} $0 == "$INSTDIR"
    DeleteRegValue HKCU "${LOCATION}" ""
    DeleteRegKey /ifempty HKCU "${LOCATION}"
  ${EndIf}
  !ifndef PREVIEW_ID
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  !endif
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
