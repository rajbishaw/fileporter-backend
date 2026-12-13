; NSIS installer hooks (Tauri v2 bundle > windows > nsis > installerHooks).
;
; Sharing listens for other computers (TCP, plus mDNS on UDP 5353). Without a
; firewall rule, Windows either asks once (and a dismissed prompt blocks
; FilePorter for good) or, on a network marked Public, blocks it silently.
; So the installer adds an inbound "allow" rule for the app on Private and
; Domain networks, and the uninstaller removes it.
;
; The default install is per-user (not elevated), and changing the firewall
; needs an administrator: netsh is tried directly first (works when the
; installer runs elevated) and otherwise run once through a UAC prompt. In
; silent installs (updates) no prompt is shown; the rule from the first
; install is still there.

!define FP_FW_RULE "FilePorter (sharing)"

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall show rule name="${FP_FW_RULE}"'
  Pop $0
  ${If} $0 != "0"
    ; Also clear the block rules Windows creates when its prompt is dismissed.
    StrCpy $R8 'advfirewall firewall delete rule name=all program="$INSTDIR\${MAINBINARYNAME}.exe"'
    StrCpy $R9 'advfirewall firewall add rule name="${FP_FW_RULE}" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" enable=yes profile=private,domain'
    nsExec::ExecToLog '"$SYSDIR\netsh.exe" $R8'
    Pop $0
    nsExec::ExecToLog '"$SYSDIR\netsh.exe" $R9'
    Pop $0
    ${If} $0 != "0"
    ${AndIfNot} ${Silent}
      ExecShellWait "runas" "$SYSDIR\cmd.exe" '/c ""$SYSDIR\netsh.exe" $R8 & "$SYSDIR\netsh.exe" $R9"' SW_HIDE
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall show rule name="${FP_FW_RULE}"'
  Pop $0
  ${If} $0 == "0"
    nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="${FP_FW_RULE}"'
    Pop $0
    ${If} $0 != "0"
    ${AndIfNot} ${Silent}
      ExecShellWait "runas" "$SYSDIR\netsh.exe" 'advfirewall firewall delete rule name="${FP_FW_RULE}"' SW_HIDE
    ${EndIf}
  ${EndIf}
!macroend
