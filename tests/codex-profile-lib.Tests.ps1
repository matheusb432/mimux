BeforeAll {
  . "$PSScriptRoot/../scripts/codex-profile.lib.ps1"
}

Describe 'Remove-LegacyPhoneProfile' {
  It 'strips a [profiles.phone] table at end of file' {
    $in = @"
model = "gpt-5.5"
approval_policy = "never"

[profiles.phone]
approval_policy = "on-request"
sandbox_mode = "workspace-write"
"@
    $out = Remove-LegacyPhoneProfile $in
    $out | Should -Not -Match '\[profiles\.phone\]'
    $out | Should -Match 'model = "gpt-5.5"'
  }

  It 'strips a [profiles.phone] table sandwiched between other tables' {
    $in = @"
model = "gpt-5.5"

[profiles.phone]
approval_policy = "on-request"

[tui]
status = "off"
"@
    $out = Remove-LegacyPhoneProfile $in
    $out | Should -Not -Match '\[profiles\.phone\]'
    $out | Should -Match '\[tui\]'           # later table preserved
    $out | Should -Match 'status = "off"'
  }

  It 'leaves content untouched when there is no legacy table' {
    $in = "model = `"gpt-5.5`"`n`n[tui]`nstatus = `"off`"`n"
    Remove-LegacyPhoneProfile $in | Should -Be $in
  }

  It 'does not strip an unrelated [profiles.other] table' {
    $in = "[profiles.other]`napproval_policy = `"never`"`n"
    Remove-LegacyPhoneProfile $in | Should -Match '\[profiles\.other\]'
  }
}

Describe 'Test-HasLegacyPhoneProfile' {
  It 'detects a legacy table' {
    Test-HasLegacyPhoneProfile "x = 1`n[profiles.phone]`ny = 2" | Should -BeTrue
  }
  It 'is false when absent' {
    Test-HasLegacyPhoneProfile "x = 1`n[tui]`ny = 2" | Should -BeFalse
  }
}

Describe 'Get-PhoneOverlayBody' {
  It 'sets approval_policy on-request (security: remote tap cannot auto-run)' {
    Get-PhoneOverlayBody | Should -Match 'approval_policy = "on-request"'
  }
  It 'sets sandbox_mode workspace-write' {
    Get-PhoneOverlayBody | Should -Match 'sandbox_mode = "workspace-write"'
  }
  It 'uses bare top-level keys, not a [profiles.x] table (codex >=0.134 format)' {
    Get-PhoneOverlayBody | Should -Not -Match '\[profiles'
  }
}
