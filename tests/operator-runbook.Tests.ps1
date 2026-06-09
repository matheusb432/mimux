BeforeAll {
  . "$PSScriptRoot/../scripts/operator-runbook.lib.ps1"
  $script:env = @{
    DDNS_DOMAIN = 'sample-app'; DDNS_TOKEN = 'tok-uuid-123'
    CADDY_PORT = '8443'; CADDY_LAN_IP = '192.0.2.8'; SAPP_PORT = '7681'
    PSMUX_SESSION = 'self'; ACME_PROD = '1'
  }
}

Describe 'Build-OperatorIsland' {
  It 'returns an island with a title and several sections' {
    $isl = Build-OperatorIsland -Env $env
    $isl.meta.title | Should -Not -BeNullOrEmpty
    @($isl.sections).Count | Should -BeGreaterThan 3
  }
  It 'embeds the live host, token, LAN IP, and ports so the operator can copy them' {
    $json = Build-OperatorIsland -Env $env | ConvertTo-Json -Depth 20
    $json | Should -Match 'sample-app\.ddns\.org'
    $json | Should -Match 'tok-uuid-123'
    $json | Should -Match '192\.0\.2\.8'
    $json | Should -Match '8443'
    $json | Should -Match '7681'
  }
  It 'marks the cert mode iOS-trusted when ACME_PROD=1' {
    (Build-OperatorIsland -Env $env | ConvertTo-Json -Depth 20) | Should -Match 'iOS-trusted'
  }
  It 'marks the cert mode NOT iOS-trusted when ACME_PROD is not 1' {
    $stg = $env.Clone(); $stg['ACME_PROD'] = '0'
    (Build-OperatorIsland -Env $stg | ConvertTo-Json -Depth 20) | Should -Match 'NOT iOS-trusted'
  }
  It 'throws naming the missing key (and never the token) on an incomplete .env' {
    $bad = $env.Clone(); $bad.Remove('DDNS_TOKEN')
    { Build-OperatorIsland -Env $bad } | Should -Throw '*DDNS_TOKEN*'
  }
  It 'has the key operator sections (values, bring-up, iPhone gate)' {
    $isl = Build-OperatorIsland -Env $env
    $headings = @($isl.sections | ForEach-Object { $_.heading })
    $headings | Should -Contain 'Your values'
    $headings | Should -Contain 'iPhone wss gate'
  }
}

Describe 'ConvertTo-RunbookMarkdown' {
  BeforeAll { $script:md = ConvertTo-RunbookMarkdown -Island (Build-OperatorIsland -Env $env) }

  It 'renders the title and every section heading' {
    $md | Should -Match '(?m)^# Phase 1 Operator Runbook$'
    foreach ($h in 'Your values', 'Preflight', 'iPhone wss gate', 'Troubleshooting') {
      $md | Should -Match "(?m)^## $h$"
    }
  }
  It 'renders the values table with the live secrets' {
    $md | Should -Match '\| Item \| Value \|'
    $md | Should -Match '\| DDNS token  \(SECRET\) \| tok-uuid-123 \|'
  }
  It 'renders steps as numbered bold lines with fenced code' {
    $md | Should -Match '\*\*Step 1 — Install the toolchain\.\*\*'
    $md | Should -Match '(?ms)```powershell\njust install\n```'
  }
  It 'renders checklists as task-list items' {
    $md | Should -Match '(?m)^- \[ \] Desktop clock is correct'
  }
  It 'renders callouts as blockquotes carrying the kind' {
    $md | Should -Match '(?m)^> \*\*DANGER — This file contains live secrets\*\*'
  }
  It 'keeps multi-line table cells single-line (no broken rows)' {
    foreach ($line in ($md -split "`n" | Where-Object { $_ -like '|*' })) {
      $line | Should -Match '\|\s*$'
    }
  }
  It 'rejects an unknown block type loudly' {
    $isl = Build-OperatorIsland -Env $env
    $isl.sections[0].blocks += [ordered]@{ type = 'nope' }
    { ConvertTo-RunbookMarkdown -Island $isl } | Should -Throw '*unknown block type*'
  }
}
