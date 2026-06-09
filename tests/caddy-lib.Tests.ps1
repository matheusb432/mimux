BeforeAll {
  . "$PSScriptRoot/../scripts/caddy.lib.ps1"
}

Describe 'Expand-Template' {
  It 'substitutes ${KEY} tokens from the hashtable' {
    Expand-Template -Text 'a=${X} b=${Y}' -Vars @{ X = '1'; Y = '2' } | Should -Be 'a=1 b=2'
  }
  It 'leaves text without tokens untouched' {
    Expand-Template -Text 'no tokens here' -Vars @{} | Should -Be 'no tokens here'
  }
  It 'throws naming the variable when a token is unresolved' {
    { Expand-Template -Text 'x=${MISSING}' -Vars @{} } | Should -Throw '*MISSING*'
  }
}

Describe 'Get-AcmeCa' {
  It 'defaults to the Let''s Encrypt staging endpoint' {
    Get-AcmeCa | Should -Be 'https://acme-staging-v02.api.letsencrypt.org/directory'
  }
  It 'returns production when -Prod' {
    Get-AcmeCa -Prod | Should -Be 'https://acme-v02.api.letsencrypt.org/directory'
  }
}

Describe 'Get-AcmeStorageDir' {
  It 'defaults to the staging CA storage dir' {
    Get-AcmeStorageDir | Should -Be 'acme-staging-v02.api.letsencrypt.org-directory'
  }
  It 'returns the production CA storage dir when -Prod' {
    Get-AcmeStorageDir -Prod | Should -Be 'acme-v02.api.letsencrypt.org-directory'
  }
}

Describe 'Build-Caddyfile' {
  BeforeAll {
    $script:tmpl = @'
{
	storage file_system {
		root ${CADDY_DATA_DIR}
	}
	acme_ca ${ACME_CA}
}

${DDNS_DOMAIN}.ddns.example:${CADDY_PORT} {
	bind ${CADDY_LAN_IP}
	tls {
		dns ddns ${DDNS_TOKEN}
	}
	reverse_proxy 127.0.0.1:${SAPP_PORT}
}
'@
    $script:env = @{
      DDNS_DOMAIN = 'sample-app'; DDNS_TOKEN = 'tok-123'
      CADDY_PORT = '8443'; CADDY_LAN_IP = '192.168.1.50'; SAPP_PORT = '7681'
    }
  }
  It 'renders bind, reverse_proxy, the dns provider, and the site address' {
    $out = Build-Caddyfile -TemplateText $tmpl -Env $env -DataDir 'C:\d' -Prod
    $out | Should -Match 'sample-app\.ddns\.org:8443'
    $out | Should -Match 'bind 192\.168\.1\.50'
    $out | Should -Match 'reverse_proxy 127\.0\.0\.1:7681'
    $out | Should -Match 'dns ddns tok-123'
    $out | Should -Match 'acme-v02\.api\.letsencrypt\.org'
  }
  It 'uses staging by default (no -Prod)' {
    (Build-Caddyfile -TemplateText $tmpl -Env $env -DataDir 'C:\d') | Should -Match 'acme-staging-v02'
  }
  It 'throws on a missing required .env key without leaking the token' {
    $bad = $env.Clone(); $bad.Remove('CADDY_LAN_IP')
    { Build-Caddyfile -TemplateText $tmpl -Env $bad -DataDir 'C:\d' } |
      Should -Throw '*CADDY_LAN_IP*'
  }
}

Describe 'Resolve-CaddyExe' {
  It 'prefers the local xcaddy build under bin/' {
    $root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-Item -ItemType Directory -Force (Join-Path $root 'bin') | Out-Null
    Set-Content -LiteralPath (Join-Path $root 'bin/caddy.exe') -Value 'x'
    try { Resolve-CaddyExe -Root $root | Should -Be (Join-Path $root 'bin/caddy.exe') }
    finally { Remove-Item -Recurse -Force $root }
  }
}

Describe 'Get-CaddyCommand' {
  It 'runs the Caddyfile adapter against the given config path' {
    (Get-CaddyCommand -ConfigPath 'C:\r\.run\Caddyfile') -join ' ' |
      Should -Be 'run --config C:\r\.run\Caddyfile --adapter caddyfile'
  }
}

Describe 'Resolve-CaddyListenerPid' {
  It 'returns the pid of a caddy-named listener' {
    Resolve-CaddyListenerPid -Rows @(@{ Pid = 42; Name = 'caddy' }) | Should -Be 42
  }
  It 'ignores a foreign listener on the port' {
    Resolve-CaddyListenerPid -Rows @(@{ Pid = 9; Name = 'pwsh' }) | Should -BeNullOrEmpty
  }
  It 'matches caddy.exe case-insensitively' {
    Resolve-CaddyListenerPid -Rows @(@{ Pid = 7; Name = 'CADDY' }) | Should -Be 7
  }
}

Describe 'Test-DDNSModulePresent' {
  It 'is true when the ddns provider line is present' {
    Test-DDNSModulePresent -ListModulesOutput @('dns.providers.route53','dns.providers.ddns','http') |
      Should -BeTrue
  }
  It 'is false when it is absent (stock caddy)' {
    Test-DDNSModulePresent -ListModulesOutput @('http','tls') | Should -BeFalse
  }
}

Describe 'Get-ddnsUpdateUrl' {
  It 'builds the update URL with domain, token, and ip' {
    Get-ddnsUpdateUrl -Domain 'sample-app' -Token 'tok' -Ip '192.168.1.50' |
      Should -Be 'https://www.ddns.example/update?domains=sample-app&token=tok&ip=192.168.1.50'
  }
  It 'leaves ip empty when omitted (DDNS keeps the current record)' {
    Get-ddnsUpdateUrl -Domain 'd' -Token 't' |
      Should -Be 'https://www.ddns.example/update?domains=d&token=t&ip='
  }
}

Describe 'Find-CaddyCert' {
  BeforeAll {
    # Drop a fake leaf cert under <root>/certificates/<caDir>/<host>/<host>.crt and
    # return its path (built so separators match Get-ChildItem's FullName). Defined
    # in BeforeAll so it is visible to the It blocks in Pester v5's run phase.
    function New-FakeLeaf {
      param($Root, $CaDir, $HostName)
      $dir = Join-Path $Root "certificates/$CaDir/$HostName"
      New-Item -ItemType Directory -Force $dir | Out-Null
      $crt = Join-Path $dir "$HostName.crt"; Set-Content -LiteralPath $crt -Value 'pem'
      return $crt
    }
  }

  It 'finds the staging leaf cert under the certificates tree by host name' {
    $root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    $crt  = New-FakeLeaf $root 'acme-staging-v02.api.letsencrypt.org-directory' 'ex.ddns.example'
    try { Find-CaddyCert -DataDir $root -HostName 'ex.ddns.example' | Should -Be $crt }
    finally { Remove-Item -Recurse -Force $root }
  }
  It 'with -Prod returns the production cert, ignoring a stale staging cert' {
    $root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-FakeLeaf $root 'acme-staging-v02.api.letsencrypt.org-directory' 'ex.ddns.example' | Out-Null
    $prod = New-FakeLeaf $root 'acme-v02.api.letsencrypt.org-directory' 'ex.ddns.example'
    try { Find-CaddyCert -DataDir $root -HostName 'ex.ddns.example' -Prod | Should -Be $prod }
    finally { Remove-Item -Recurse -Force $root }
  }
  It 'without -Prod returns the staging cert, ignoring a production cert' {
    $root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    $stg  = New-FakeLeaf $root 'acme-staging-v02.api.letsencrypt.org-directory' 'ex.ddns.example'
    New-FakeLeaf $root 'acme-v02.api.letsencrypt.org-directory' 'ex.ddns.example' | Out-Null
    try { Find-CaddyCert -DataDir $root -HostName 'ex.ddns.example' | Should -Be $stg }
    finally { Remove-Item -Recurse -Force $root }
  }
  It 'with -Prod returns null when only a staging cert exists' {
    $root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-FakeLeaf $root 'acme-staging-v02.api.letsencrypt.org-directory' 'ex.ddns.example' | Out-Null
    try { Find-CaddyCert -DataDir $root -HostName 'ex.ddns.example' -Prod | Should -BeNullOrEmpty }
    finally { Remove-Item -Recurse -Force $root }
  }
  It 'returns null when no cert exists' {
    Find-CaddyCert -DataDir 'Z:\nope' -HostName 'ex.ddns.example' | Should -BeNullOrEmpty
  }
}

Describe 'Test-CertNotExpired' {
  It 'is true for a future NotAfter' {
    Test-CertNotExpired -NotAfter (Get-Date).AddDays(30) | Should -BeTrue
  }
  It 'is false for a past NotAfter' {
    Test-CertNotExpired -NotAfter (Get-Date).AddDays(-1) | Should -BeFalse
  }
}

Describe 'Test-BoundToAddress' {
  It 'passes when every listener equals the expected LAN IP' {
    Test-BoundToAddress -Listeners @('192.168.1.50') -Expected '192.168.1.50' | Should -BeTrue
  }
  It 'fails on 0.0.0.0 (any)' {
    Test-BoundToAddress -Listeners @('192.168.1.50','0.0.0.0') -Expected '192.168.1.50' | Should -BeFalse
  }
  It 'fails on :: (IPv6 any)' {
    Test-BoundToAddress -Listeners @('::') -Expected '192.168.1.50' | Should -BeFalse
  }
  It 'fails when there are no listeners' {
    Test-BoundToAddress -Listeners @() -Expected '192.168.1.50' | Should -BeFalse
  }
}
