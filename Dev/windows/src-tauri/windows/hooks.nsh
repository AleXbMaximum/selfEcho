; Where a network profile does not notify, Windows Firewall blocks selfEcho without asking anyone,
; so installing adds the rule selfEcho needs and uninstalling removes it. Changing the firewall
; takes elevation, which this per-user installer lacks: Windows asks once, for both commands. When
; the user declines, the install still succeeds, and selfEcho reports the block itself.
; The commands are those of `commands` in `src/firewall.rs`, which explains them; change both.

!macro NSIS_HOOK_POSTINSTALL
  ClearErrors
  ExecShellWait "runas" "$SYSDIR\cmd.exe" '/d /v:off /s /c ""$SYSDIR\netsh.exe" advfirewall firewall delete rule name=all dir=in program="$INSTDIR\${MAINBINARYNAME}.exe" & "$SYSDIR\netsh.exe" advfirewall firewall add rule name=selfEcho dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=TCP profile=private remoteip=localsubnet enable=yes"' SW_HIDE
  ${If} ${Errors}
    DetailPrint "Windows Firewall was not changed. selfEcho will report the block when it starts."
    ClearErrors
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; An update installs again right after, at the same path.
  ${If} $UpdateMode <> 1
    ClearErrors
    ExecShellWait "runas" "$SYSDIR\netsh.exe" 'advfirewall firewall delete rule name=all dir=in program="$INSTDIR\${MAINBINARYNAME}.exe"' SW_HIDE
    ${If} ${Errors}
      DetailPrint "Windows Firewall was not changed; its rule for selfEcho stays."
      ClearErrors
    ${EndIf}
  ${EndIf}
!macroend
