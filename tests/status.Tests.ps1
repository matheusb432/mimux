BeforeAll {
  . "$PSScriptRoot/../scripts/status.ps1"
}

Describe 'Test-LoopbackOnly' {
  It 'passes when the only listener is 127.0.0.1' {
    Test-LoopbackOnly -Listeners @('127.0.0.1') | Should -BeTrue
  }
  It 'fails on 0.0.0.0 (IPv4 any)' {
    Test-LoopbackOnly -Listeners @('127.0.0.1','0.0.0.0') | Should -BeFalse
  }
  It 'fails on :: (IPv6 any)' {
    Test-LoopbackOnly -Listeners @('::') | Should -BeFalse
  }
  It 'fails on an explicit LAN address' {
    Test-LoopbackOnly -Listeners @('192.168.1.50') | Should -BeFalse
  }
}
