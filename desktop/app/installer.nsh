!macro NSIS_HOOK_PREUNINSTALL
  ; Take this app's jobs out of Windows Task Scheduler. Settings and markdown stay.
  ExecWait '"$INSTDIR\markdown-library.exe" --remove-schedules'
!macroend
