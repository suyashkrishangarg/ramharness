; Puts the bundled engine (ramharness.exe, next to the app) on the user's
; PATH so `ramharness` works in any new terminal, and takes it off again on
; uninstall. The user Path is edited in the registry unexpanded and with its
; registry type kept, so entries such as %USERPROFILE%\bin keep their form.
; Clearing a dummy variable afterwards tells open programs that the
; environment changed.
;
; Then setup-deps.ps1 (bundled as a resource) installs what ramharness works
; with: Node.js when npm is missing, trail, and the ego lite browser. Each step
; is skipped when its tool is there; a failed step is logged to
; %LOCALAPPDATA%\ramharness\setup-deps.log and does not fail the install.
; An update from inside the app ($UpdateMode is 1, the installer ran with
; /UPDATE) skips it: the tools were set up by the first install, and an update
; should take seconds, not minutes.

; The other programs are named before anything changes. An unattended install (/S or /P) and an
; update do not stop to ask.
!macro NSIS_HOOK_PREINSTALL
  ${If} $UpdateMode <> 1
  ${AndIf} $PassiveMode <> 1
    MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Besides ramharness, this installs the tools it works with, unless you have them:$\r$\n$\r$\n- Node.js$\r$\n- trail$\r$\n- the ego lite browser (it asks for administrator approval)$\r$\n$\r$\nIt also adds the ramharness command to your PATH. Windows Settings, Apps removes them; for trail, run: npm uninstall -g @trailhq/trail-code" /SD IDOK IDOK ramharness_go
    Abort
    ramharness_go:
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d='$INSTDIR'; $$k=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$p=[string]$$k.GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); $$kind=if ($$k.GetValueNames() -contains 'Path') { $$k.GetValueKind('Path') } else { 'ExpandString' }; $$parts=@($$p -split ';' | Where-Object { $$_ }); if ($$parts -notcontains $$d) { $$k.SetValue('Path', (($$parts + $$d) -join ';'), $$kind); [Environment]::SetEnvironmentVariable('RAMHARNESS_PATH_CHANGED', $$null, 'User') }"`
  ${If} $UpdateMode <> 1
    DetailPrint "Installing Node.js, trail and ego lite (this can take a few minutes)..."
    nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\setup-deps.ps1"`
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d='$INSTDIR'; $$k=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$p=[string]$$k.GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); $$kind=if ($$k.GetValueNames() -contains 'Path') { $$k.GetValueKind('Path') } else { 'ExpandString' }; $$parts=@($$p -split ';' | Where-Object { $$_ -and $$_ -ne $$d }); $$k.SetValue('Path', ($$parts -join ';'), $$kind); [Environment]::SetEnvironmentVariable('RAMHARNESS_PATH_CHANGED', $$null, 'User')"`
!macroend
