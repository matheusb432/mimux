BeforeAll {
  . "$PSScriptRoot/../scripts/psmux-pick.lib.ps1"
}

Describe 'ConvertTo-SessionSlug' {
  It 'passes through an already-safe name' {
    ConvertTo-SessionSlug 'acme' | Should -Be 'acme'
  }
  It 'replaces dots (tmux forbids them in names)' {
    ConvertTo-SessionSlug 'my.project' | Should -Be 'my_project'
  }
  It 'replaces colons (tmux target separator)' {
    ConvertTo-SessionSlug 'a:b' | Should -Be 'a_b'
  }
  It 'replaces spaces and other punctuation' {
    ConvertTo-SessionSlug 'hello world!' | Should -Be 'hello_world_'
  }
  It 'keeps hyphens and underscores' {
    ConvertTo-SessionSlug 'foo-bar_baz' | Should -Be 'foo-bar_baz'
  }
}

Describe 'Get-SessionNames' {
  It 'returns names from raw lines' {
    Get-SessionNames @('acme','beta') | Should -Be @('acme','beta')
  }
  It 'drops empty and whitespace-only lines' {
    Get-SessionNames @('acme','','  ','beta') | Should -Be @('acme','beta')
  }
  It 'returns an empty array for no input' {
    @(Get-SessionNames @()).Count | Should -Be 0
  }
  It 'returns an empty array for null' {
    @(Get-SessionNames $null).Count | Should -Be 0
  }
}

Describe 'Get-AttachVerb' {
  It 'attaches when not inside a tmux/psmux client' {
    Get-AttachVerb -InTmux $false | Should -Be 'attach-session'
  }
  It 'switches the client when already inside tmux/psmux (nested attach is refused)' {
    Get-AttachVerb -InTmux $true | Should -Be 'switch-client'
  }
}

Describe 'Get-NewSessionPlan' {
  It 'outside tmux: create-or-attach in one step' {
    $p = Get-NewSessionPlan -Name 'acme' -InTmux $false
    $p | Should -HaveCount 1
    ($p[0] -join ' ') | Should -Be 'new-session -A -s acme'
  }
  It 'inside tmux: create detached, then switch the client (nested attach refused)' {
    $p = Get-NewSessionPlan -Name 'acme' -InTmux $true
    $p | Should -HaveCount 2
    ($p[0] -join ' ') | Should -Be 'new-session -d -s acme'
    ($p[1] -join ' ') | Should -Be 'switch-client -t acme'
  }
}

Describe 'Resolve-PickChoice' {
  BeforeAll { $script:sessions = @('acme','beta','gleep') }

  It 'quits on q' {
    (Resolve-PickChoice 'q' $sessions).Action | Should -Be 'quit'
  }
  It 'treats empty input as a no-op refresh' {
    (Resolve-PickChoice '' $sessions).Action | Should -Be 'none'
  }
  It 'starts a new session on n' {
    (Resolve-PickChoice 'n' $sessions).Action | Should -Be 'new'
  }
  It 'attaches by 1-based index' {
    $r = Resolve-PickChoice '2' $sessions
    $r.Action | Should -Be 'attach'
    $r.Target | Should -Be 'beta'
  }
  It 'attaches by exact name' {
    $r = Resolve-PickChoice 'gleep' $sessions
    $r.Action | Should -Be 'attach'
    $r.Target | Should -Be 'gleep'
  }
  It 'rejects an out-of-range index' {
    (Resolve-PickChoice '9' $sessions).Action | Should -Be 'invalid'
  }
  It 'rejects index 0 (list is 1-based)' {
    (Resolve-PickChoice '0' $sessions).Action | Should -Be 'invalid'
  }
  It 'rejects an unknown name' {
    (Resolve-PickChoice 'nope' $sessions).Action | Should -Be 'invalid'
  }
}
