; Controller Hub NSIS installer hook.
; The application must request a graceful helper shutdown before starting an update.
; NSIS is a final safety gate only: it never force-terminates the elevated helper.
; If the helper is still running, abort so an active/unknown controller session is preserved.

!macro NSIS_HOOK_PREINSTALL
  StrCmp $UpdateMode "1" 0 ctrlhub_update_wait_done

  StrCpy $R9 0
  ctrlhub_graceful_wait:
    nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$state = Join-Path $env:ProgramData ControllerHub\Recovery\hidhide-mask-state.json; if ((Get-Process -Name controller-hub-xinput-helper -ErrorAction SilentlyContinue) -or (Test-Path -LiteralPath $state)) { exit 1 } else { exit 0 }"'
    Pop $R8
    Pop $R7
    StrCmp $R8 "0" ctrlhub_update_wait_done
    IntOp $R9 $R9 + 1
    IntCmp $R9 40 ctrlhub_helper_timeout
    Sleep 500
    Goto ctrlhub_graceful_wait

  ctrlhub_helper_timeout:
    MessageBox MB_ICONSTOP|MB_OK "Controller Hub kann das Update nicht sicher fortsetzen: Der XInput-Helfer ist noch aktiv oder eine HidHide-Wiederherstellung steht aus. Es wurde nichts zwangsweise beendet. Beende das Spiel, stoppe die Controller-Kompatibilität und führe eine ausstehende HidHide-Wiederherstellung in Controller Hub aus. Starte das Update danach erneut."
    Abort

  ctrlhub_update_wait_done:
!macroend
