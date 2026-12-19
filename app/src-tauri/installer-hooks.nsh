; PickZero NSIS installer hooks (bundle.windows.nsis.installerHooks).
; ASCII only: NSIS script encoding for non-ASCII text is unverified on a
; real Windows build, so this notice stays in English. The Korean
; explanation lives in app/INSTALLER_NOTICES.md in the source
; repository, which is NOT bundled in the installer, so the message
; below is self-contained and must not refer the user to that file.
;
; Uninstalling PickZero does NOT delete user data or API keys.
; This hook only informs the user; it deletes nothing, because the
; residual data (history, settings, backups, stored keys) may still be
; wanted for a later reinstall.
!macro NSIS_HOOK_POSTUNINSTALL
  ; Skip the notice during an update/reinstall pass and in silent mode.
  StrCmp $UpdateMode "1" pickzero_uninstall_notice_done
  IfSilent pickzero_uninstall_notice_done
  MessageBox MB_OK|MB_ICONINFORMATION "PickZero has been removed, but your data and API keys were NOT deleted.$\r$\n$\r$\nStill on this PC:$\r$\n- App data folder: %APPDATA%\com.freeaihub.app (freeaihub.db and freeaihub.db.bak-* backups)$\r$\n- API keys in Windows Credential Manager (service name: FreeAIHub)$\r$\n- Files you exported yourself (for example Markdown exports)$\r$\n$\r$\n To remove everything, delete that folder and the FreeAIHub entries in Windows Credential Manager manually."
  pickzero_uninstall_notice_done:
!macroend
