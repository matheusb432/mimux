# Integration tests for the live flow: real psmux pseudo-terminals and a real
# sapp-serve process. Slower than the unit suite and require sapp-serve+psmux on PATH, so
# they run via `just test-flow`, not the fast `just test`.
#
# Key idea: psmux/tmux IS a scriptable pty. `new-session -d` + `send-keys` +
# `capture-pane` reproduces the exact pseudo-terminal that broke Clear-Host,
# with no browser and no phone. Every session here is prefixed `sapptest-` and
# killed in teardown, so your real `self` session is never touched.

# Skip the whole live suite (cleanly, not as errors) when the tools it drives
# are not installed - e.g. CI without scoop/cargo. `just install` provides them.
$script:_root = Split-Path $PSScriptRoot -Parent
$script:_serveExe = (Get-Command sapp-serve -ErrorAction SilentlyContinue).Source
if (-not $script:_serveExe) {
  foreach ($rel in @('target/release/sapp-serve.exe', 'server/target/release/sapp-serve.exe')) {
    $cand = Join-Path $script:_root $rel
    if (Test-Path $cand) { $script:_serveExe = $cand; break }
  }
}
$script:ToolsMissing = -not ((Get-Command psmux -ErrorAction SilentlyContinue) -and $script:_serveExe)

BeforeAll {
  . "$PSScriptRoot/flow.harness.ps1"
  . "$PSScriptRoot/../scripts/psmux-pick.lib.ps1"
  . "$PSScriptRoot/../scripts/up.lib.ps1"
  $script:psmux = (Get-Command psmux -ErrorAction SilentlyContinue).Source
  $script:root  = Split-Path $PSScriptRoot -Parent
  # Resolve the exe here (run phase) rather than trusting a discovery-time var -
  # Pester v5 does not reliably carry top-level script vars into BeforeAll.
  $script:serve = Resolve-ServeExe -Root $script:root
  $script:pick  = Join-Path $root 'scripts/psmux-pick.ps1'
  if (-not $ToolsMissing) { Remove-TestSessions }  # sweep leftovers from a crashed run
}

Describe 'picker in a real pty' -Tag 'Integration' -Skip:$ToolsMissing {
  BeforeEach { $script:sess = New-TestId 'pick' }
  AfterEach  { Remove-TestSessions }

  It 'renders the menu without crashing (regression: Clear-Host invalid-handle)' {
    # Launch the picker inside a headless psmux pty.
    & $psmux new-session -d -x 120 -y 30 -s $sess "pwsh -NoProfile -File `"$pick`""
    $pane = Wait-ForPane -Session $sess -Pattern 'psmux sessions' -TimeoutMs 5000

    $pane | Should -Match 'psmux sessions'
    $pane | Should -Not -Match 'invalid handle'
    $pane | Should -Not -Match 'CursorPosition'
    $pane | Should -Not -Match 'Reconnect'
  }

  It 'lists an existing session by full name (regression: truncated to 1 char)' {
    $victim = New-TestId 'victim'
    & $psmux new-session -d -s $victim 'pwsh -NoProfile -NoExit'
    & $psmux new-session -d -x 120 -y 30 -s $sess "pwsh -NoProfile -File `"$pick`""
    # Wait for the victim LINE to render, not just the header: capture-pane can
    # snapshot a frame after the header but before the session list (~12% flake).
    # Mirror the multiplex test below, which waits on the name it asserts.
    $pane = Wait-ForPane -Session $sess -Pattern ([regex]::Escape($victim)) -TimeoutMs 5000

    $pane | Should -Match ([regex]::Escape($victim))
  }

  It 'reports invalid input instead of crashing' {
    & $psmux new-session -d -x 120 -y 30 -s $sess "pwsh -NoProfile -File `"$pick`""
    Wait-ForPane -Session $sess -Pattern 'psmux sessions' -TimeoutMs 5000 | Out-Null

    & $psmux send-keys -t $sess 'definitely-not-a-session' Enter
    $pane = Wait-ForPane -Session $sess -Pattern 'no such session' -TimeoutMs 5000

    $pane | Should -Match 'no such session'
    $pane | Should -Not -Match 'Exception'
  }

  It 'creating a session via the picker makes it appear for the next connection' {
    $newName = New-TestId 'made'
    & $psmux new-session -d -x 120 -y 30 -s $sess "pwsh -NoProfile -File `"$pick`""
    Wait-ForPane -Session $sess -Pattern 'psmux sessions' -TimeoutMs 5000 | Out-Null

    & $psmux send-keys -t $sess 'n' Enter
    Wait-ForPane -Session $sess -Pattern 'new session name' -TimeoutMs 5000 | Out-Null
    & $psmux send-keys -t $sess $newName Enter

    # The picker's `new-session -A` must have created it; poll the live list until
    # it appears (or time out, leaving the assertion to report the miss).
    $deadline = [Environment]::TickCount + 5000
    do {
      Start-Sleep -Milliseconds 150
      $names = Get-SessionNames @(& $psmux list-sessions -F '#{session_name}' 2>$null)
    } while (($names -notcontains $newName) -and ([Environment]::TickCount -lt $deadline))

    $names | Should -Contain $newName
  }
}

Describe 'multiplex independence' -Tag 'Integration' -Skip:$ToolsMissing {
  AfterEach { Remove-TestSessions }

  # NOTE: proving two LIVE clients render two sessions without bleed needs two real
  # attached clients (sapp-serve/phone) - that is the manual maturity-gate step, not a
  # headless concern. Here we prove the headless half: each picker connection lists
  # sessions independently from its own process, and the attach-verb decision is
  # unit-tested in picker-lib.Tests.ps1 (Get-AttachVerb).
  It 'each picker connection enumerates sessions from its own process' {
    $shared = New-TestId 'shared'
    & $psmux new-session -d -s $shared 'pwsh -NoProfile -NoExit'

    $pa = New-TestId 'pa'; $pb = New-TestId 'pb'
    & $psmux new-session -d -x 120 -y 30 -s $pa "pwsh -NoProfile -File `"$pick`""
    & $psmux new-session -d -x 120 -y 30 -s $pb "pwsh -NoProfile -File `"$pick`""
    $paneA = Wait-ForPane -Session $pa -Pattern ([regex]::Escape($shared)) -TimeoutMs 5000
    $paneB = Wait-ForPane -Session $pb -Pattern ([regex]::Escape($shared)) -TimeoutMs 5000

    $paneA | Should -Match ([regex]::Escape($shared))
    $paneB | Should -Match ([regex]::Escape($shared))
  }
}

Describe 'sapp-serve liveness' -Tag 'Integration' -Skip:$ToolsMissing {
  AfterEach {
    if ($script:serveProc -and -not $script:serveProc.HasExited) {
      Stop-Process -Id $script:serveProc.Id -Force -ErrorAction SilentlyContinue
    }
    Remove-TestSessions
  }

  It 'serves on loopback and STAYS up (regression: serve silently exits)' {
    $port = 7699  # off the default 7681 to avoid clashing with a real `just up`
    $args = @('--interface','127.0.0.1','--port',$port,'--pick',$pick)
    $script:serveProc = Start-Process -FilePath $serve -ArgumentList $args -WorkingDirectory $root -PassThru -WindowStyle Hidden

    $up = Wait-ForHttp -Url "http://127.0.0.1:$port" -TimeoutMs 5000
    $up | Should -BeTrue

    # Still alive a second later (ttyd's bug was exiting right after start).
    Start-Sleep -Milliseconds 1000
    $script:serveProc.HasExited | Should -BeFalse

    $listeners = @(Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction SilentlyContinue |
                   Select-Object -Expand LocalAddress)
    $listeners | Should -Not -Contain '0.0.0.0'
    $listeners | Should -Contain '127.0.0.1'
  }
}

# These drive the REAL up.ps1 on the default port 7681 and kill sapp-serve in teardown.
# If something is already listening there (a real `just up`), skip so we never
# tear down the user's live session.
$script:PortBusy = [bool](Get-NetTCPConnection -State Listen -LocalPort 7681 -ErrorAction SilentlyContinue)

Describe 'up.ps1 end-to-end' -Tag 'Integration' -Skip:($ToolsMissing -or $PortBusy) {
  BeforeAll {
    $script:up   = Join-Path $root 'scripts/up.ps1'
    $script:down = Join-Path $root 'scripts/down.ps1'
    $script:pidf = Join-Path $root '.run/serve.pid'
  }
  AfterEach {
    if (Test-Path $down) { pwsh -NoProfile -File $down 2>&1 | Out-Null }
    Get-Process sapp-serve -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  }

  It 'brings sapp-serve up on the default port and writes a live pidfile' {
    pwsh -NoProfile -File $up 2>&1 | Out-Null

    Test-Path $pidf | Should -BeTrue
    $thePid = (Get-Content $pidf).Trim()
    (Get-Process -Id $thePid -ErrorAction SilentlyContinue) | Should -Not -BeNullOrEmpty

    $listeners = @(Get-NetTCPConnection -State Listen -LocalPort 7681 -ErrorAction SilentlyContinue |
                   Select-Object -Expand LocalAddress)
    $listeners | Should -Contain '127.0.0.1'
    $listeners | Should -Not -Contain '0.0.0.0'
  }

  It 'down.ps1 stops sapp-serve and removes the pidfile' {
    pwsh -NoProfile -File $up 2>&1 | Out-Null
    $thePid = (Get-Content $pidf).Trim()

    pwsh -NoProfile -File $down 2>&1 | Out-Null

    Test-Path $pidf | Should -BeFalse
    (Get-Process -Id $thePid -ErrorAction SilentlyContinue) | Should -BeNullOrEmpty
  }

  It 'fails loudly when the port is already taken (regression: silent dead port)' {
    # Occupy 7681 with a throwaway listener, then up.ps1 must throw, not lie.
    $blocker = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 7681)
    $blocker.Start()
    try {
      $out = pwsh -NoProfile -File $up 2>&1 | Out-String
      $LASTEXITCODE | Should -Not -Be 0
      $out | Should -Match 'failed to start listening|in use'
    } finally {
      $blocker.Stop()
    }
  }
}
