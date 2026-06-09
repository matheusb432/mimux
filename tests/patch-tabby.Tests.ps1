BeforeAll {
  . "$PSScriptRoot/../scripts/patch-tabby.ps1"
}

Describe 'Set-PsmuxProfiles' {
  BeforeEach {
    $script:tmp = Join-Path ([IO.Path]::GetTempPath()) ("tabby-" + [guid]::NewGuid() + ".yaml")
    @'
version: 8
profiles:
  - type: local
    name: self
    options:
      command: pwsh.exe
      args:
        - '-nologo'
    id: local:custom:pwsh-self:x
  - type: local
    name: code
    options:
      command: pwsh.exe
      args:
        - '-nologo'
    id: local:custom:pwsh-code:y
  - type: local
    name: pwsh
    options:
      command: pwsh.exe
      args:
        - '-nologo'
    id: local:custom:pwsh:z
'@ | Set-Content -LiteralPath $script:tmp
  }
  AfterEach { Remove-Item -LiteralPath $script:tmp -ErrorAction SilentlyContinue }

  It 'rewrites args for self and code to launch a cwd-derived psmux session' {
    Set-PsmuxProfiles -ConfigPath $script:tmp | Out-Null
    $cfg = ConvertFrom-Yaml (Get-Content -Raw $script:tmp)
    $expected = 'psmux new -A -s (((Split-Path -Leaf $PWD) -replace ''[^A-Za-z0-9_-]'',''_''))'
    ($cfg.profiles | Where-Object name -eq 'self').options.args[-1] | Should -Be $expected
    ($cfg.profiles | Where-Object name -eq 'code').options.args[-1] | Should -Be $expected
  }

  It 'leaves the bare pwsh profile untouched' {
    Set-PsmuxProfiles -ConfigPath $script:tmp | Out-Null
    $cfg = ConvertFrom-Yaml (Get-Content -Raw $script:tmp)
    ($cfg.profiles | Where-Object name -eq 'pwsh').options.args | Should -Be @('-nologo')
  }

  It 'is idempotent: second run makes no change and writes no second backup' {
    Set-PsmuxProfiles -ConfigPath $script:tmp | Out-Null
    $afterFirst = Get-Content -Raw $script:tmp
    $changed = Set-PsmuxProfiles -ConfigPath $script:tmp
    $changed | Should -BeFalse
    (Get-Content -Raw $script:tmp) | Should -Be $afterFirst
    (Get-ChildItem -LiteralPath (Split-Path $script:tmp) -Filter ((Split-Path $script:tmp -Leaf) + '.bak-*')).Count | Should -Be 1
  }
}
