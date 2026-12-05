; PointHub uninstall hook (keep this file pure ASCII).
;
; The uninstaller confirm page is provided by the Tauri NSIS template and has a
; checkbox whose text we override in windows\SimpChinese.nsh / English.nsh to
; "keep account data". Checked = keep data, unchecked = delete data (default).

; In-place upgrades keep the old shortcut icon because Explorer caches it per
; .lnk file. Ask the shell to rebuild its icon cache right after installing;
; failures are non-fatal (some systems block ie4uinit in restricted sessions).
!macro NSIS_HOOK_POSTINSTALL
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

  ; Shortcuts are created as ${PRODUCTNAME}.lnk, then renamed by the app to the
  ; Chinese display name on first run. Delete both spellings; wildcards keep
  ; this file pure ASCII.
  Delete "$DESKTOP\*PointHub*.lnk"
  Delete "$SMPROGRAMS\*PointHub*.lnk"
!macroend
