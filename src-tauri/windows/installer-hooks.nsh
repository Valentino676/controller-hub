; Controller Hub NSIS installer hook.
; The elevated XInput helper may remain alive after the app's graceful stop.
; Give it a short grace period, then terminate the helper process tree before
; replacing its executable. This hook runs only for in-app updater installs.

!macro NSIS_HOOK_PREINSTALL
  StrCmp $UpdateMode "1" 0 ctrlhub_update_wait_done

  ; First allow the helper to exit cleanly for up to 10 seconds.
  StrCpy $R9 0
  ctrlhub_graceful_wait:
    nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "if (Get-Process -Name controller-hub-xinput-helper -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"'
    Pop $R8
    Pop $R7
    StrCmp $R8 "0" ctrlhub_update_wait_done
    IntOp $R9 $R9 + 1
    IntCmp $R9 20 ctrlhub_force_stop
    Sleep 500
    Goto ctrlhub_graceful_wait

  ; The helper is still holding its image open. The updater is elevated, so
  ; stop only our uniquely named helper (including any child process tree).
  ctrlhub_force_stop:
    nsExec::ExecToStack '"$SYSDIR\System32\taskkill.exe" /F /T /IM controller-hub-xinput-helper.exe'
    Pop $R8
    Pop $R7

  ; Confirm Windows has released the image before NSIS extracts the new file.
  StrCpy $R9 0
  ctrlhub_verify_exit:
    nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "if (Get-Process -Name controller-hub-xinput-helper -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"'
    Pop $R8
    Pop $R7
    StrCmp $R8 "0" ctrlhub_update_wait_done
    IntOp $R9 $R9 + 1
    IntCmp $R9 20 ctrlhub_helper_timeout
    Sleep 500
    Goto ctrlhub_verify_exit

  ctrlhub_helper_timeout:
    MessageBox MB_ICONSTOP|MB_OK "Controller Hub kann das Update nicht fortsetzen: Windows haelt den XInput-Helfer weiterhin offen. Bitte Windows neu starten und das Update danach erneut versuchen."
    Abort

  ctrlhub_update_wait_done:
!macroend
