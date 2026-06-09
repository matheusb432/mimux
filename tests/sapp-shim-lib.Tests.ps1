BeforeAll {
  . "$PSScriptRoot/../scripts/sapp-shim.lib.ps1"
}

Describe 'Get-ClaudeProjectDir' {
  It 'slugs a normal repo cwd (colon + backslashes -> dashes)' {
    Get-ClaudeProjectDir -Cwd 'C:\Users\developer\projects\mimux' -ClaudeHome 'C:\Users\developer\.claude' |
      Should -Be 'C:\Users\developer\.claude\projects\C--Users-developer-self-mimux'
  }
  It 'also replaces dots in path segments' {
    Get-ClaudeProjectDir -Cwd 'C:\Users\developer\.claude-mem\x' -ClaudeHome 'C:\Users\developer\.claude' |
      Should -Be 'C:\Users\developer\.claude\projects\C--Users-developer--claude-mem-x'
  }
  It 'keeps hyphens and underscores in the slug' {
    Get-ClaudeProjectDir -Cwd 'C:\a\foo-bar_baz' -ClaudeHome 'H' |
      Should -Be 'H\projects\C--a-foo-bar_baz'
  }
}

Describe 'Select-NewTranscript' {
  It 'returns the file present in After but not Before' {
    Select-NewTranscript -Before @('a.jsonl') -After @('a.jsonl','b.jsonl') | Should -Be 'b.jsonl'
  }
  It 'returns the last (newest, caller-sorted) when several are new' {
    Select-NewTranscript -Before @() -After @('a.jsonl','b.jsonl') | Should -Be 'b.jsonl'
  }
  It 'returns $null when nothing is new' {
    Select-NewTranscript -Before @('a.jsonl') -After @('a.jsonl') | Should -BeNullOrEmpty
  }
  It 'handles an empty Before' {
    Select-NewTranscript -Before @() -After @('only.jsonl') | Should -Be 'only.jsonl'
  }
}

Describe 'Get-SessionNdjsonPath' {
  It 'builds the .run/sessions path for a session name' {
    Get-SessionNdjsonPath -RepoRoot 'C:\repo' -Name 'self' |
      Should -Be 'C:\repo\.run\sessions\self.ndjson'
  }
}

Describe 'Test-SameVolume' {
  It 'true for two paths on the same drive' {
    Test-SameVolume -A 'C:\repo\.run\x.ndjson' -B 'C:\Users\m\.claude\y.jsonl' | Should -BeTrue
  }
  It 'false across drives' {
    Test-SameVolume -A 'C:\repo\x' -B 'D:\data\y' | Should -BeFalse
  }
  It 'is case-insensitive on the drive letter' {
    Test-SameVolume -A 'c:\x' -B 'C:\y' | Should -BeTrue
  }
}
