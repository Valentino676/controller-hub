; Controller Hub NSIS installer hook.
; The elevated FiveM XInput helper is a separate process. The app closes its
; named pipe during updater shutdown; the helper then disposes HIDMaestro and
; exits. Do not replace its executable until Windows releases the image lock.
;
; Wait for both the app and helper. This avoids NSIS asking the user to retry
; or ignore a helper that is still shutting down during an in-app update.
; Maximum wait: 180 x 500 ms = 90 seconds. Manual installs are unaffected.

!macro NSIS_HOOK_PREINSTALL
  Push $R8
  Push $R9

  StrCmp $UpdateMode "1" 0 ctrlhub_wait_done

  StrCpy $R9 0
  ctrlhub_wait_for_process_images:
    ; Check the main application image.
    IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 ctrlhub_check_helper
    ClearErrors
    FileOpen $R8 "$INSTDIR\${MAINBINARYNAME}.exe" a
    IfErrors ctrlhub_still_locked
    FileClose $R8

  ctrlhub_check_helper:
    ; The helper runs elevated and may need a moment to observe pipe closure
    ; and release its driver/HID resources after the parent app exits.
    IfFileExists "$INSTDIR\resources\controller-hub-xinput-helper.exe" 0 ctrlhub_wait_done
    ClearErrors
    FileOpen $R8 "$INSTDIR\resources\controller-hub-xinput-helper.exe" a
    IfErrors ctrlhub_still_locked
    FileClose $R8
    Goto ctrlhub_wait_done

  ctrlhub_still_locked:
    IntOp $R9 $R9 + 1
    IntCmp $R9 180 ctrlhub_wait_timeout
    Sleep 500
    Goto ctrlhub_wait_for_process_images

  ctrlhub_wait_timeout:
    MessageBox MB_ICONSTOP|MB_OK "Controller Hub kann das Update nicht sicher fortsetzen, weil der XInput-Helfer oder die App-Datei weiterhin verwendet wird. Bitte Controller Hub und den FiveM-Modus vollständig schließen und das Update erneut starten."
    Abort

  ctrlhub_wait_done:
  Pop $R9
  Pop $R8
!macroend
