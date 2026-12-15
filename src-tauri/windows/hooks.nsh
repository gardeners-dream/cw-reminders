; Installer hooks for Sticky Reminders (run inside Tauri's NSIS installer).
;
; 1. Moving on from version 1.x. Those were Electron apps installed by a
;    different installer, in a different folder, under different registry keys.
;    This removes that program (never the user's reminders, which live in
;    %APPDATA%\Sticky Reminders and are shared by both versions).
; 2. Starting the app after a silent install when asked to with --force-run.
;    That is how the 1.x updater (electron-updater) runs an update:
;        Setup.exe --updated /S --force-run
;    and this version's own updater passes the same switches.

!define SR_V1_GUID "a4479f0c-b92e-5e98-b77e-2672ec02333d" ; electron-builder's id for com.stickyreminders.app
!define SR_V1_EXE "Sticky Reminders.exe"
!define SR_UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!define SR_RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define SR_RUN_APPROVED "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

; Remove a 1.x program folder, but only if it really is one (it has the Electron
; app archive in it) and is not the folder being installed into.
!macro SR_REMOVE_V1_DIR DIR
  ${If} "${DIR}" != ""
  ${AndIf} "${DIR}" != "$INSTDIR"
  ${AndIf} ${FileExists} "${DIR}\resources\app.asar"
    ; The old app is normally already closing (it started this installer). Make sure.
    ; No /T: this installer may be a child of that app and must not be taken down with it.
    nsExec::Exec 'taskkill /F /IM "${SR_V1_EXE}"'
    Pop $R8
    Sleep 700
    RMDir /r "${DIR}"
    ${If} ${FileExists} "${DIR}\${SR_V1_EXE}"
      Sleep 2000
      RMDir /r "${DIR}"
    ${EndIf}
    ; Anything still locked is removed by the new app shortly after it starts.
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; --- the 1.0.2 one-click installer ---
  ReadRegStr $R7 HKCU "Software\${SR_V1_GUID}" "InstallLocation"
  !insertmacro SR_REMOVE_V1_DIR "$R7"
  !insertmacro SR_REMOVE_V1_DIR "$LOCALAPPDATA\Programs\sticky-reminders"
  DeleteRegKey HKCU "${SR_UNINST}\${SR_V1_GUID}"
  DeleteRegKey HKCU "${SR_UNINST}\{${SR_V1_GUID}}"
  DeleteRegKey HKCU "Software\${SR_V1_GUID}"
  ; --- the earlier zip install (Install.cmd) ---
  !insertmacro SR_REMOVE_V1_DIR "$LOCALAPPDATA\Programs\Sticky Reminders"
  DeleteRegKey HKCU "${SR_UNINST}\StickyReminders"
  ; --- start-with-Windows entries that point at the old program ---
  ; (the new app writes its own, named "Sticky Reminders", when it starts)
  DeleteRegValue HKCU "${SR_RUN}" "com.stickyreminders.app"
  DeleteRegValue HKCU "${SR_RUN}" "electron.app.Sticky Reminders"
  DeleteRegValue HKCU "${SR_RUN_APPROVED}" "com.stickyreminders.app"
  DeleteRegValue HKCU "${SR_RUN_APPROVED}" "electron.app.Sticky Reminders"
  ReadRegStr $R7 HKCU "${SR_RUN}" "Sticky Reminders"
  ${If} $R7 != ""
    ${StrLoc} $R8 "$R7" "$INSTDIR\${MAINBINARYNAME}.exe" ">"
    ${If} $R8 == ""
      DeleteRegValue HKCU "${SR_RUN}" "Sticky Reminders"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The desktop and Start menu shortcuts have the same names as the 1.x ones,
  ; so the installer has just re-pointed them at this version.
  ${If} ${Silent}
    ${GetParameters} $R7
    ClearErrors
    ${GetOptions} $R7 "--force-run" $R8
    ${IfNot} ${Errors}
      nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
    ${EndIf}
    ClearErrors
  ${EndIf}
!macroend
