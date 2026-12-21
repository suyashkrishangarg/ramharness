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

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d='$INSTDIR'; $$k=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$p=[string]$$k.GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); $$kind=if ($$k.GetValueNames() -contains 'Path') { $$k.GetValueKind('Path') } else { 'ExpandString' }; $$parts=@($$p -split ';' | Where-Object { $$_ }); if ($$parts -notcontains $$d) { $$k.SetValue('Path', (($$parts + $$d) -join ';'), $$kind); [Environment]::SetEnvironmentVariable('RAMHARNESS_PATH_CHANGED', $$null, 'User') }"`
  DetailPrint "Installing Node.js, trail and ego lite (this can take a few minutes)..."
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\setup-deps.ps1"`
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d='$INSTDIR'; $$k=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$p=[string]$$k.GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); $$kind=if ($$k.GetValueNames() -contains 'Path') { $$k.GetValueKind('Path') } else { 'ExpandString' }; $$parts=@($$p -split ';' | Where-Object { $$_ -and $$_ -ne $$d }); $$k.SetValue('Path', ($$parts -join ';'), $$kind); [Environment]::SetEnvironmentVariable('RAMHARNESS_PATH_CHANGED', $$null, 'User')"`
!macroend
