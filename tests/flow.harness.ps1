#requires -version 7
# Test harness for the live flow. Drives real psmux pseudo-terminals headlessly
# and polls a real sapp-serve. All test sessions share the SAPP_TEST_PREFIX so teardown
# never touches a user's real sessions.

$script:SAPP_TEST_PREFIX = 'sapptest'
$script:_psmux = (Get-Command psmux -ErrorAction SilentlyContinue).Source

# Unique-ish session id without Math.random / Date (unavailable / non-determinism).
# A monotonic counter plus the role keeps names short and collision-free per run.
$script:_idCounter = 0
function New-TestId {
  param([string]$Role = 's')
  $script:_idCounter++
  "{0}-{1}-{2}" -f $script:SAPP_TEST_PREFIX, $Role, $script:_idCounter
}

# Capture a psmux pane's visible text (the rendered pty contents).
function Get-Pane {
  param([Parameter(Mandatory)][string]$Session)
  (& $script:_psmux capture-pane -t $Session -p 2>$null) -join "`n"
}

# Poll a pane until it matches a regex or times out. Returns the final pane text.
function Wait-ForPane {
  param(
    [Parameter(Mandatory)][string]$Session,
    [Parameter(Mandatory)][string]$Pattern,
    [int]$TimeoutMs = 5000,
    [int]$PollMs = 150
  )
  $deadline = [Environment]::TickCount + $TimeoutMs
  $pane = ''
  while ([Environment]::TickCount -lt $deadline) {
    $pane = Get-Pane -Session $Session
    if ($pane -match $Pattern) { return $pane }
    Start-Sleep -Milliseconds $PollMs
  }
  return $pane  # caller asserts; return last seen for a useful failure message
}

# Poll an HTTP endpoint until it answers or times out.
function Wait-ForHttp {
  param(
    [Parameter(Mandatory)][string]$Url,
    [int]$TimeoutMs = 5000,
    [int]$PollMs = 150
  )
  $deadline = [Environment]::TickCount + $TimeoutMs
  while ([Environment]::TickCount -lt $deadline) {
    try {
      $r = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec 2
      if ($r.StatusCode -ge 200 -and $r.StatusCode -lt 500) { return $true }
    } catch { }
    Start-Sleep -Milliseconds $PollMs
  }
  return $false
}

# Is a session currently attached by at least one client?
function Test-SessionAttached {
  param([Parameter(Mandatory)][string]$Session)
  $v = & $script:_psmux display-message -t $Session -p '#{session_attached}' 2>$null
  if ($null -eq $v) { return $false }   # session may not exist (yet)
  return ([string]$v).Trim() -eq '1'
}

# Poll until a session reports an attached client (or time out).
function Wait-ForAttached {
  param(
    [Parameter(Mandatory)][string]$Session,
    [int]$TimeoutMs = 5000,
    [int]$PollMs = 150
  )
  $deadline = [Environment]::TickCount + $TimeoutMs
  while ([Environment]::TickCount -lt $deadline) {
    if (Test-SessionAttached -Session $Session) { return $true }
    Start-Sleep -Milliseconds $PollMs
  }
  return $false
}

# Spawn a real sapp-serve-like client: a detached pwsh, running OUTSIDE tmux, that runs
# the picker and attaches. We host it in its own psmux "holder" session so it has
# a pty, but clear $TMUX inside so the picker uses attach-session (not nested).
# Returns the holder session name (kill via Remove-TestSessions).
function Start-PickerClient {
  param([Parameter(Mandatory)][string]$PickerPath,[string]$Role='cli')
  $holder = New-TestId $Role
  $cmd = "`$env:TMUX=`$null; `$env:TMUX_PANE=`$null; & '$PickerPath'"
  & $script:_psmux new-session -d -x 120 -y 30 -s $holder "pwsh -NoProfile -Command `"$cmd`"" | Out-Null
  return $holder
}

# Kill every session whose name starts with the test prefix.
function Remove-TestSessions {
  $raw = & $script:_psmux list-sessions -F '#{session_name}' 2>$null
  foreach ($name in @($raw)) {
    if ($name -and $name.StartsWith($script:SAPP_TEST_PREFIX)) {
      & $script:_psmux kill-session -t $name 2>$null | Out-Null
    }
  }
}
