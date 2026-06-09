BeforeAll {
  . "$PSScriptRoot/../scripts/up.lib.ps1"
}

Describe 'Get-ServeCommand' {
  It 'multiplex mode (no session): serves the picker' {
    $cmd = Get-ServeCommand -Port 7681 -Pick 'C:\p\pick.ps1'
    ($cmd -join ' ') | Should -Be '--interface 127.0.0.1 --port 7681 --pick C:\p\pick.ps1'
  }

  It 'always binds loopback only (never 0.0.0.0)' {
    $cmd = Get-ServeCommand -Port 7681 -Pick 'C:\p\pick.ps1'
    $cmd | Should -Not -Contain '0.0.0.0'
    $cmd | Should -Contain '127.0.0.1'
  }

  It 'mirror mode (session set): attaches that one session via --attach' {
    $cmd = Get-ServeCommand -Port 9000 -Pick 'C:\p\pick.ps1' `
             -Session 'self' -Psmux 'C:\t\psmux.exe' -Conf 'C:\c\psmux.conf'
    ($cmd -join ' ') | Should -Be '--interface 127.0.0.1 --port 9000 --attach self --conf C:\c\psmux.conf --psmux C:\t\psmux.exe'
  }

  It 'honors a custom port' {
    $cmd = Get-ServeCommand -Port 12345 -Pick 'C:\p\pick.ps1'
    $cmd | Should -Contain '12345'
  }
}

Describe 'Resolve-ServeListenerPid' {
  # Pure core of the ownership check: given listener (pid,name) rows, return the
  # pid of the one actually named 'sapp-serve'.
  It 'returns the pid of a sapp-serve-named listener' {
    Resolve-ServeListenerPid -Rows @(@{ Pid = 100; Name = 'sapp-serve' }) | Should -Be 100
  }
  It 'ignores a foreign listener (port taken by something else)' {
    Resolve-ServeListenerPid -Rows @(@{ Pid = 200; Name = 'pwsh' }) | Should -BeNullOrEmpty
  }
  It 'picks sapp-serve even when a foreign listener also exists' {
    $rows = @(@{ Pid = 200; Name = 'pwsh' }, @{ Pid = 100; Name = 'sapp-serve' })
    Resolve-ServeListenerPid -Rows $rows | Should -Be 100
  }
  It 'returns nothing for no listeners' {
    Resolve-ServeListenerPid -Rows @() | Should -BeNullOrEmpty
  }
  It 'matches sapp-serve.exe name case-insensitively' {
    Resolve-ServeListenerPid -Rows @(@{ Pid = 7; Name = 'SAPP-SERVE' }) | Should -Be 7
  }
}

Describe 'Get-ServeMode' {
  It 'is multiplex when no session given' {
    Get-ServeMode -Session $null | Should -Match 'multiplex'
  }
  It 'is mirror when a session is given' {
    Get-ServeMode -Session 'self' | Should -Match 'mirror'
  }
}
