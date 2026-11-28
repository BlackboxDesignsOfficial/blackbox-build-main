; Blackbox Build: NSIS installer hooks (bundle.windows.nsis.installerHooks).
;
; Builds made before the app had its own identity installed `grok-app.exe`
; and registered the `grok://` link handler and the "Grok Skin Pack" file
; type, all pointing at that binary. After installing blackbox-build.exe,
; remove whatever still points at the old binary in this install folder so
; nothing launches a file that is gone. Entries that point anywhere else
; (another app) are left alone.

; $0 = registry value to inspect. Sets $1 to 1 when it names
; $INSTDIR\grok-app.exe, the old binary of this install folder (StrCmp is
; case-insensitive). A grok-app.exe anywhere else belongs to another app.
Function BBNamesOldExe
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  StrCpy $1 0
  StrCpy $5 "$INSTDIR\grok-app.exe"
  StrLen $6 $5
  StrLen $3 $0
  IntOp $3 $3 - $6
  StrCpy $2 0
  bb_scan:
    IntCmp $2 $3 0 0 bb_done
    StrCpy $4 $0 $6 $2
    StrCmp $4 $5 bb_found
    IntOp $2 $2 + 1
    Goto bb_scan
  bb_found:
    StrCpy $1 1
  bb_done:
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
FunctionEnd

!macro NSIS_HOOK_POSTINSTALL
  Push $0
  Push $1
  Delete "$INSTDIR\grok-app.exe"

  ReadRegStr $0 HKCU "Software\Classes\grok\shell\open\command" ""
  Call BBNamesOldExe
  StrCmp $1 1 0 +2
    DeleteRegKey HKCU "Software\Classes\grok"

  ReadRegStr $0 HKCU "Software\Classes\Grok Skin Pack\shell\open\command" ""
  Call BBNamesOldExe
  StrCmp $1 1 0 +2
    DeleteRegKey HKCU "Software\Classes\Grok Skin Pack"
  Pop $1
  Pop $0
!macroend
