; Controller Hub NSIS installer hook.
; The app requests the virtual-output worker to stop before download/install.
; The elevated helper owns the HIDMaestro context and exits only after the
; named-pipe client disconnects and its resources are disposed. Poll the
; PROCESS itself; probing the EXE with FileOpen does not prove it has exited.

!include "LogicLib.nsh"

!macro NSIS_HOOK_PREINSTALL
  StrCmp $UpdateMode "1" 0 ctrlhub_update_wait_done

  StrCpy $R9 0
  ctrlhub_wait_for_helper_exit:
    ; PowerShell returns 1 while the elevated helper is still running, 0 once
    ; it has exited. nsExec runs quietly and returns the child exit code.
    nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "if ((Get-Process -Name controller-hub-xinput-helper -ErrorAction SilentlyContinue) -ne $$null) { exit 1 } else { exit 0 }"'
    Pop $R8
    StrCmp $R8 "0" ctrlhub_update_wait_done

    IntOp $R9 $R9 + 1
    IntCmp $R9 180 ctrlhub_helper_timeout
    Sleep 500
    Goto ctrlhub_wait_for_helper_exit

  ctrlhub_helper_timeout:
    MessageBox MB_ICONSTOP|MB_OK "Controller Hub kann das Update nicht fortsetzen: Der erhöhte XInput-Helfer wurde trotz beendetem Update-Vorgang nicht freigegeben. Bitte den FiveM-Modus beenden und Controller Hub schließen. Starte das Update danach erneut."
    Abort

  ctrlhub_update_wait_done:
!macroend
