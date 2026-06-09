BeforeAll {
  . "$PSScriptRoot/../scripts/add-psmux-profile.ps1"
}

Describe 'Add-PsmuxProfile' {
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
'@ | Set-Content -LiteralPath $script:tmp
  }
  AfterEach {
    $dir = Split-Path $script:tmp
    $leaf = Split-Path $script:tmp -Leaf
    Get-ChildItem -LiteralPath $dir -Filter "$leaf*" -ErrorAction SilentlyContinue |
      Remove-Item -Force -ErrorAction SilentlyContinue
  }

  It 'adds a psmux local profile starting in the given cwd' {
    $changed = Add-PsmuxProfile -ConfigPath $script:tmp -Cwd 'C:\seed' -PickerScript 'C:\x\psmux-pick.ps1'
    $changed | Should -BeTrue
    $cfg = ConvertFrom-Yaml (Get-Content -Raw $script:tmp)
    $p = @($cfg.profiles | Where-Object { $_.type -eq 'local' -and $_.name -eq 'psmux' })
    $p.Count | Should -Be 1
    $p[0].options.command | Should -Be 'pwsh.exe'
    $p[0].options.cwd | Should -Be 'C:\seed'
    $p[0].options.args[-1] | Should -Be "& 'C:\x\psmux-pick.ps1'"
  }

  It 'leaves the pre-existing self profile untouched' {
    Add-PsmuxProfile -ConfigPath $script:tmp -Cwd 'C:\seed' -PickerScript 'C:\x\psmux-pick.ps1' | Out-Null
    $cfg = ConvertFrom-Yaml (Get-Content -Raw $script:tmp)
    ($cfg.profiles | Where-Object name -eq 'self').options.args | Should -Be @('-nologo')
  }

  It 'writes a timestamped backup before changing the config' {
    Add-PsmuxProfile -ConfigPath $script:tmp -Cwd 'C:\seed' -PickerScript 'C:\x\psmux-pick.ps1' | Out-Null
    $dir = Split-Path $script:tmp
    $leaf = Split-Path $script:tmp -Leaf
    (Get-ChildItem -LiteralPath $dir -Filter "$leaf.bak-*").Count | Should -Be 1
  }

  It 'is idempotent: a second run makes no change and adds no second profile or backup' {
    Add-PsmuxProfile -ConfigPath $script:tmp -Cwd 'C:\seed' -PickerScript 'C:\x\psmux-pick.ps1' | Out-Null
    $afterFirst = Get-Content -Raw $script:tmp
    $changed = Add-PsmuxProfile -ConfigPath $script:tmp -Cwd 'C:\seed' -PickerScript 'C:\x\psmux-pick.ps1'
    $changed | Should -BeFalse
    (Get-Content -Raw $script:tmp) | Should -Be $afterFirst
    $cfg = ConvertFrom-Yaml (Get-Content -Raw $script:tmp)
    @($cfg.profiles | Where-Object name -eq 'psmux').Count | Should -Be 1
    $dir = Split-Path $script:tmp
    $leaf = Split-Path $script:tmp -Leaf
    (Get-ChildItem -LiteralPath $dir -Filter "$leaf.bak-*").Count | Should -Be 1
  }
}
