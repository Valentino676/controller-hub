; Controller Hub NSIS installer hook.
; Tauri's updater launches the NSIS installer and exits the app immediately.
; On Windows the installer can race the old process while it is still releasing
; its executable image, resulting in "Failed to kill Controller Hub".
; During in-app updates only, wait briefly for the installed executable to be
; released. Tauri's normal Restart Manager check still runs afterwards and
; remains responsible for closing a genuinely running app.
;
; Maximum wait: 40 x 250 ms = 10 seconds. Manual installs are unaffected.

!macro NSIS_HOOK_PREINSTALL
  Push $R8
  Push $R9

  StrCmp $UpdateMode "1" 0 ctrlhub_wait_done

  StrCpy $R9 0
  ctrlhub_wait_for_exit:
    IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 ctrlhub_wait_done

    ClearErrors
    ; Append mode does not modify the executable. Windows refuses this open
    ; while the running process still holds the image for execution.
    FileOpen $R8 "$INSTDIR\${MAINBINARYNAME}.exe" a
    IfErrors ctrlhub_executable_still_locked

    FileClose $R8
    Goto ctrlhub_wait_done

  ctrlhub_executable_still_locked:
    IntOp $R9 $R9 + 1
    IntCmp $R9 40 ctrlhub_wait_done
    Sleep 250
    Goto ctrlhub_wait_for_exit

  ctrlhub_wait_done:
  Pop $R9
  Pop $R8
!macroend
