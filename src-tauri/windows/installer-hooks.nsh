; JasonShell NSIS installer hooks (Tauri `bundle.windows.nsis.installerHooks`).
;
; Why this exists: the stock Tauri template runs NSIS_HOOK_PREINSTALL / NSIS_HOOK_PREUNINSTALL immediately before its
; "is the app running" macro, and that macro KILLS every `jason-shell.exe` of the user (silently in /S mode). For a shell
; replacement a kill is unacceptable: the taskbar and the AppBar work area are restored only by the graceful exit (and by
; the watchdog, which is the same `jason-shell.exe` and may still be restoring the taskbar for several seconds).
;
; So both hooks run the INSTALLED image as `jason-shell.exe --internal-installer-exit-request [--confirmed]` first:
;   exit 0  nothing of ours is running any more (the helper waited, bounded, for the shell and the watchdog to be gone)
;   exit 10 probe only: a shell is running and needs the user's confirmation
;   exit 11 the shell refused the request, 12 processes still present after the bounded wait, 2 bad arguments
; Anything but 0 ends in Abort BEFORE the stock macro can run, so nothing is ever force-closed. The confirmed request is
; sent only after an interactive Yes. Silent and passive installs never ask and never end someone's shell: they refuse.
;
; The helper is the INSTALLED image. An installed build that predates this verb would not know it and could start a
; second shell instead; the first release is the first to ship the hooks, and every later build must keep the verb.
;
; Not here by design: no process killing, no launching of the shell (the stock "Run JasonShell" finish box and the explicit
; /R flag remain the only launch paths), no startup registration, and no deletion of user data (speech models and state).

!macro NSIS_HOOK_PREINSTALL
  ; Fresh install: no installed image, nothing to ask.
  IfFileExists "$INSTDIR\jason-shell.exe" +2 0
  Goto jasonshell_exit_request_done_install

  ClearErrors
  ExecWait '"$INSTDIR\jason-shell.exe" --internal-installer-exit-request' $0
  IfErrors jasonshell_exit_request_failed_install 0
  ${If} $0 = 0
    Goto jasonshell_exit_request_done_install
  ${EndIf}
  ${If} $0 <> 10
    Goto jasonshell_exit_request_failed_install
  ${EndIf}

  ; A shell is running. Without a UI there is nobody to confirm: refuse instead of ending it.
  IfSilent jasonshell_exit_request_unattended_install 0
  ${If} $PassiveMode = 1
    Goto jasonshell_exit_request_unattended_install
  ${EndIf}
  MessageBox MB_YESNO|MB_ICONQUESTION "JasonShell is running. Close it now so Setup can continue?$\r$\n$\r$\nIt exits the same way as Exit in its Settings: the taskbar is restored first and nothing is force-closed." IDYES jasonshell_exit_request_confirmed_install IDNO jasonshell_exit_request_declined_install

jasonshell_exit_request_confirmed_install:
  ClearErrors
  ExecWait '"$INSTDIR\jason-shell.exe" --internal-installer-exit-request --confirmed' $0
  IfErrors jasonshell_exit_request_failed_install 0
  ${If} $0 = 0
    Goto jasonshell_exit_request_done_install
  ${EndIf}
  Goto jasonshell_exit_request_failed_install

jasonshell_exit_request_unattended_install:
  System::Call 'kernel32::AttachConsole(i -1)i.r0'
  ${If} $0 <> 0
    System::Call 'kernel32::GetStdHandle(i -11)i.r0'
    FileWrite $0 "JasonShell is running and an unattended install never closes it. Exit JasonShell, then run Setup again. Nothing was stopped.$\r$\n"
  ${EndIf}
  Abort "JasonShell is running and an unattended install never closes it. Exit JasonShell, then run Setup again. Nothing was stopped."

jasonshell_exit_request_declined_install:
  Abort "Setup was cancelled because JasonShell is still running. Exit JasonShell from its Settings, then run Setup again. Nothing was stopped."

jasonshell_exit_request_failed_install:
  Abort "JasonShell did not close, so Setup stopped before changing anything. Exit JasonShell from its Settings, wait a few seconds, then run Setup again. Nothing was force-closed."

jasonshell_exit_request_done_install:
  ; Every path that proceeds ends here, the fresh-install skip included. The stock macro that runs next kills every
  ; jason-shell.exe of the user by NAME, so refuse unless none is left (the helper only waited for its own sight of them).
  nsis_tauri_utils::FindProcessCurrentUser "jason-shell.exe"
  Pop $R0
  ${If} $R0 = 0
    Abort "A JasonShell process is still running, so Setup stopped before changing anything. Exit JasonShell, wait a few seconds, then run Setup again. Nothing was force-closed."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; User data is never deleted: speech models and state live in the app data folders. The stock "Delete app data"
  ; checkbox would remove the whole app data directory, so it is forced off before the template evaluates it.
  StrCpy $DeleteAppDataCheckboxState 0

  IfFileExists "$INSTDIR\jason-shell.exe" +2 0
  Goto jasonshell_exit_request_done_uninstall

  ClearErrors
  ExecWait '"$INSTDIR\jason-shell.exe" --internal-installer-exit-request' $0
  IfErrors jasonshell_exit_request_failed_uninstall 0
  ${If} $0 = 0
    Goto jasonshell_exit_request_done_uninstall
  ${EndIf}
  ${If} $0 <> 10
    Goto jasonshell_exit_request_failed_uninstall
  ${EndIf}

  IfSilent jasonshell_exit_request_unattended_uninstall 0
  ${If} $PassiveMode = 1
    Goto jasonshell_exit_request_unattended_uninstall
  ${EndIf}
  MessageBox MB_YESNO|MB_ICONQUESTION "JasonShell is running. Close it now so the uninstall can continue?$\r$\n$\r$\nIt exits the same way as Exit in its Settings: the taskbar is restored first and nothing is force-closed." IDYES jasonshell_exit_request_confirmed_uninstall IDNO jasonshell_exit_request_declined_uninstall

jasonshell_exit_request_confirmed_uninstall:
  ClearErrors
  ExecWait '"$INSTDIR\jason-shell.exe" --internal-installer-exit-request --confirmed' $0
  IfErrors jasonshell_exit_request_failed_uninstall 0
  ${If} $0 = 0
    Goto jasonshell_exit_request_done_uninstall
  ${EndIf}
  Goto jasonshell_exit_request_failed_uninstall

jasonshell_exit_request_unattended_uninstall:
  System::Call 'kernel32::AttachConsole(i -1)i.r0'
  ${If} $0 <> 0
    System::Call 'kernel32::GetStdHandle(i -11)i.r0'
    FileWrite $0 "JasonShell is running and an unattended uninstall never closes it. Exit JasonShell, then run the uninstaller again. Nothing was stopped.$\r$\n"
  ${EndIf}
  Abort "JasonShell is running and an unattended uninstall never closes it. Exit JasonShell, then run the uninstaller again. Nothing was stopped."

jasonshell_exit_request_declined_uninstall:
  Abort "The uninstall was cancelled because JasonShell is still running. Exit JasonShell from its Settings, then run the uninstaller again. Nothing was stopped."

jasonshell_exit_request_failed_uninstall:
  Abort "JasonShell did not close, so the uninstall stopped before removing anything. Exit JasonShell from its Settings, wait a few seconds, then run the uninstaller again. Nothing was force-closed."

jasonshell_exit_request_done_uninstall:
  ; Same final guard as the install hook: the stock macro would kill whatever is still running by name.
  nsis_tauri_utils::FindProcessCurrentUser "jason-shell.exe"
  Pop $R0
  ${If} $R0 = 0
    Abort "A JasonShell process is still running, so the uninstall stopped before removing anything. Exit JasonShell, wait a few seconds, then run the uninstaller again. Nothing was force-closed."
  ${EndIf}
!macroend
