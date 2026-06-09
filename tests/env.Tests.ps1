BeforeAll {
  . "$PSScriptRoot/../scripts/_env.ps1"
}

Describe 'Get-DotEnv' {
  It 'parses KEY=VALUE, ignores comments/blanks, strips quotes' {
    $tmp = New-TemporaryFile
    @(
      '# a comment',
      '',
      'SAPP_PORT=7681',
      'PSMUX_SESSION = self',
      'QUOTED="with spaces"'
    ) | Set-Content -LiteralPath $tmp

    $env = Get-DotEnv -Path $tmp

    $env['SAPP_PORT'] | Should -Be '7681'
    $env['PSMUX_SESSION']   | Should -Be 'self'
    $env['QUOTED']          | Should -Be 'with spaces'
    $env.ContainsKey('# a comment') | Should -BeFalse
    Remove-Item -LiteralPath $tmp
  }

  It 'returns an empty hashtable when the file is missing' {
    (Get-DotEnv -Path 'Z:\does\not\exist.env').Count | Should -Be 0
  }

  It 'strips an inline # comment but keeps a hash inside the value' {
    $tmp = New-TemporaryFile
    @(
      'CADDY_PORT=8443          # the bridge port',
      'ACME_PROD=1   # production',
      'HASHY=ab#cd              # comments need a leading space',
      'QC="with spaces"   # trailing comment after a quoted value'
    ) | Set-Content -LiteralPath $tmp

    $env = Get-DotEnv -Path $tmp

    $env['CADDY_PORT'] | Should -Be '8443'
    $env['ACME_PROD']  | Should -Be '1'
    $env['HASHY']      | Should -Be 'ab#cd'
    $env['QC']         | Should -Be 'with spaces'
    Remove-Item -LiteralPath $tmp
  }
}
