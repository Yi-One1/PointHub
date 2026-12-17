; PointHub installer/uninstaller hooks.
;
; Shortcut naming:
; - Tauri's installer creates "PointHub.lnk" (productName) in the Start Menu
;   (and on the Desktop for passive/silent installs).
; - The user-facing shortcut is "积分枢纽PointHub.lnk".
; - A user may also have their own "PointHub.lnk" (e.g. a preview script).
;   Never delete or overwrite it just because the name matches.
;
; The uninstaller confirm page is provided by the Tauri NSIS template and has a
; checkbox whose text we override in windows\SimpChinese.nsh / English.nsh to
; "keep account data". Checked = keep data, unchecked = delete data (default).

!define PH_SHORTCUT_CN "积分枢纽PointHub.lnk"
!define PH_BACKUP_ROOT "$TEMP\PointHub-install-backup"

; Sets $ShortcutTargetMatches to 1 when LNK points at our executable.
; Checks both the current binary name and the previous one (renames).
!macro PH_IS_OWN_SHORTCUT LNK
  !insertmacro IsShortcutTarget "${LNK}" "$INSTDIR\pointhub.exe"
  Pop $ShortcutTargetMatches
  ${If} $ShortcutTargetMatches = 0
  ${AndIf} $OldMainBinaryName != ""
    !insertmacro IsShortcutTarget "${LNK}" "$INSTDIR\$OldMainBinaryName"
    Pop $ShortcutTargetMatches
  ${EndIf}
!macroend

; Before anything can overwrite/delete a user-owned PointHub.lnk, keep a copy.
; (The previous release's uninstaller used a wildcard delete, so this also runs
; in .onInit before the reinstall page can launch that old uninstaller.)
!macro PH_BACKUP_USER_SHORTCUT DIR TAG
  ${If} ${FileExists} "${DIR}\PointHub.lnk"
    !insertmacro PH_IS_OWN_SHORTCUT "${DIR}\PointHub.lnk"
    ${If} $ShortcutTargetMatches = 0
      CreateDirectory "${PH_BACKUP_ROOT}\${TAG}"
      Delete "${PH_BACKUP_ROOT}\${TAG}\PointHub.lnk"
      CopyFiles /SILENT "${DIR}\PointHub.lnk" "${PH_BACKUP_ROOT}\${TAG}"
    ${EndIf}
  ${EndIf}
!macroend

; Put the user's own PointHub.lnk back if it was removed or replaced.
!macro PH_RESTORE_USER_SHORTCUT DIR TAG
  ${If} ${FileExists} "${PH_BACKUP_ROOT}\${TAG}\PointHub.lnk"
    ${IfNot} ${FileExists} "${DIR}\PointHub.lnk"
      CopyFiles /SILENT "${PH_BACKUP_ROOT}\${TAG}\PointHub.lnk" "${DIR}"
    ${EndIf}
  ${EndIf}
!macroend

; Move the installer-created PointHub.lnk to the Chinese display name.
; If the Chinese name already points at us, refresh it and drop the duplicate.
; A Chinese-named file that is not ours is left alone.
!macro PH_SETTLE_SHORTCUT DIR
  ${If} ${FileExists} "${DIR}\PointHub.lnk"
    !insertmacro PH_IS_OWN_SHORTCUT "${DIR}\PointHub.lnk"
    ${If} $ShortcutTargetMatches = 1
      ${If} ${FileExists} "${DIR}\${PH_SHORTCUT_CN}"
        !insertmacro PH_IS_OWN_SHORTCUT "${DIR}\${PH_SHORTCUT_CN}"
        ${If} $ShortcutTargetMatches = 1
          !insertmacro SetShortcutTarget "${DIR}\${PH_SHORTCUT_CN}" "$INSTDIR\pointhub.exe"
          !insertmacro SetLnkAppUserModelId "${DIR}\${PH_SHORTCUT_CN}"
          Delete "${DIR}\PointHub.lnk"
        ${EndIf}
      ${Else}
        Rename "${DIR}\PointHub.lnk" "${DIR}\${PH_SHORTCUT_CN}"
        !insertmacro SetShortcutTarget "${DIR}\${PH_SHORTCUT_CN}" "$INSTDIR\pointhub.exe"
        !insertmacro SetLnkAppUserModelId "${DIR}\${PH_SHORTCUT_CN}"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro PH_DELETE_OWN_SHORTCUTS DIR TAG
  FindFirst $R8 $R9 "${DIR}\*PointHub*.lnk"
  ${If} $R8 != ""
    ph_del_loop_${TAG}:
      !insertmacro PH_IS_OWN_SHORTCUT "${DIR}\$R9"
      ${If} $ShortcutTargetMatches = 1
        !insertmacro UnpinShortcut "${DIR}\$R9"
        Delete "${DIR}\$R9"
      ${EndIf}
      FindNext $R8 $R9
      StrCmp $R9 "" ph_del_done_${TAG} 0
      Goto ph_del_loop_${TAG}
    ph_del_done_${TAG}:
  ${EndIf}
  FindClose $R8
!macroend

; Runs at the end of .onInit, before the reinstall page can launch an older
; uninstaller. Skip during silent in-place updates: shortcuts are left intact.
!macro NSIS_HOOK_PREINIT
  ${If} $UpdateMode <> 1
    RMDir /r "${PH_BACKUP_ROOT}"
    !insertmacro PH_BACKUP_USER_SHORTCUT "$DESKTOP" "desktop"
    !insertmacro PH_BACKUP_USER_SHORTCUT "$SMPROGRAMS" "menu"
  ${EndIf}
!macroend

; Finish-page checkbox: create/refresh only the Chinese-named shortcut, never
; Tauri's default PointHub.lnk (which could collide with a user shortcut).
!macro NSIS_HOOK_PREFINISHPAGE
  !undef MUI_FINISHPAGE_SHOWREADME_FUNCTION
  !define MUI_FINISHPAGE_SHOWREADME_FUNCTION PH_CreateDesktopShortcut
  Function PH_CreateDesktopShortcut
    ${If} $NoShortcutMode = 1
      Return
    ${EndIf}
    ${If} ${FileExists} "$DESKTOP\${PH_SHORTCUT_CN}"
      !insertmacro PH_IS_OWN_SHORTCUT "$DESKTOP\${PH_SHORTCUT_CN}"
      ${If} $ShortcutTargetMatches = 1
        !insertmacro SetShortcutTarget "$DESKTOP\${PH_SHORTCUT_CN}" "$INSTDIR\pointhub.exe"
        !insertmacro SetLnkAppUserModelId "$DESKTOP\${PH_SHORTCUT_CN}"
      ${EndIf}
      Return
    ${EndIf}
    CreateShortcut "$DESKTOP\${PH_SHORTCUT_CN}" "$INSTDIR\pointhub.exe"
    !insertmacro SetLnkAppUserModelId "$DESKTOP\${PH_SHORTCUT_CN}"
  FunctionEnd
!macroend

; In-place upgrades keep the old shortcut icon because Explorer caches it per
; .lnk file. Ask the shell to rebuild its icon cache right after installing;
; failures are non-fatal (some systems block ie4uinit in restricted sessions).
!macro NSIS_HOOK_POSTINSTALL
  ${If} $UpdateMode <> 1
    !insertmacro PH_SETTLE_SHORTCUT "$DESKTOP"
    !insertmacro PH_SETTLE_SHORTCUT "$SMPROGRAMS"
    !insertmacro PH_RESTORE_USER_SHORTCUT "$DESKTOP" "desktop"
    !insertmacro PH_RESTORE_USER_SHORTCUT "$SMPROGRAMS" "menu"
    RMDir /r "${PH_BACKUP_ROOT}"
  ${EndIf}

  nsExec::Exec '"$SYSDIR\ie4uinit.exe" -show'
  Pop $0
  nsExec::Exec '"$SYSDIR\ie4uinit.exe" -ClearIconCache'
  Pop $0

  ; Runtime cannot change Windows Firewall without UAC, so ask once here.
  ; Already-allowed installs return immediately (in-place upgrades won't prompt).
  ${If} ${Silent}
    nsExec::Exec '"$INSTDIR\pointhub.exe" --firewall-install --quiet'
  ${Else}
    nsExec::Exec '"$INSTDIR\pointhub.exe" --firewall-install'
  ${EndIf}
  Pop $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Kill a running instance first: its files keep the data directory locked.
  nsExec::Exec 'taskkill /F /IM pointhub.exe'
  Pop $0

  ; $DeleteAppDataCheckboxState is set when the confirm page is left.
  ; Empty means the page was skipped (silent uninstall) -> default: delete.
  ${If} $DeleteAppDataCheckboxState == "1"
    ${If} ${Silent}
      nsExec::Exec '"$INSTDIR\pointhub.exe" --purge-app --quiet'
    ${Else}
      nsExec::Exec '"$INSTDIR\pointhub.exe" --purge-app'
    ${EndIf}
  ${Else}
    ${If} ${Silent}
      nsExec::Exec '"$INSTDIR\pointhub.exe" --purge-data --quiet'
    ${Else}
      nsExec::Exec '"$INSTDIR\pointhub.exe" --purge-data'
    ${EndIf}
  ${EndIf}
  Pop $0

  ; Installer-owned registry keys: remove even when the user keeps the data.
  DeleteRegKey HKCU "Software\${MANUFACTURER}\${PRODUCTNAME}"
  DeleteRegKey /ifempty HKCU "Software\${MANUFACTURER}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"

  ; Delete only shortcuts that actually target pointhub.exe. A user shortcut
  ; named PointHub.lnk (for example a preview script) must survive uninstall.
  ; During /UPDATE keep existing shortcuts untouched.
  ${If} $UpdateMode <> 1
    !insertmacro PH_DELETE_OWN_SHORTCUTS "$DESKTOP" "desktop"
    !insertmacro PH_DELETE_OWN_SHORTCUTS "$SMPROGRAMS" "menu"
  ${EndIf}
!macroend