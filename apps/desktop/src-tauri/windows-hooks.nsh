; Bundle the CrispASR/GGML runtime DLLs next to tafseel-desktop.exe.
;
; They are staged into src-tauri\target\release by stage-windows-runtime.rs,
; which runs in beforeBundleCommand after Cargo has built the CrispASR tree.
; Tauri defines TAURIDIR (the canonical directory holding tauri.conf.json)
; before including this hook, so the DLL paths are independent of the
; generated installer script's location in target\release\nsis\x64.
; Install them in POSTINSTALL so the NSIS template has already stopped a
; running copy of Tafseel (releasing DLL locks) before overwriting files.

!macro TafseelRuntimeDlls
  SetOutPath "$INSTDIR"
  File /oname=crispasr.dll "${TAURIDIR}\target\release\crispasr.dll"
  File /oname=ggml.dll "${TAURIDIR}\target\release\ggml.dll"
  File /oname=ggml-base.dll "${TAURIDIR}\target\release\ggml-base.dll"
  File /oname=ggml-cpu.dll "${TAURIDIR}\target\release\ggml-cpu.dll"
  File /oname=DirectML.dll "${TAURIDIR}\target\release\DirectML.dll"
  File /oname=vcomp140.dll "${TAURIDIR}\target\release\vcomp140.dll"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro TafseelRuntimeDlls
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$INSTDIR\crispasr.dll"
  Delete "$INSTDIR\ggml.dll"
  Delete "$INSTDIR\ggml-base.dll"
  Delete "$INSTDIR\ggml-cpu.dll"
  Delete "$INSTDIR\DirectML.dll"
  Delete "$INSTDIR\vcomp140.dll"
  RMDir "$INSTDIR"
!macroend
