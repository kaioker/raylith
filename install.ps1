# Installs Raylith Editor on Windows, or updates it, from the newest release on GitHub:
#
#   irm https://raw.githubusercontent.com/kaioker/raylith/main/install.ps1 | iex
#
# The setup it downloads isn't run until it has passed its checks: that the list of
# checksums is signed with Raylith's release key, and the download's own checksum. It
# installs for you alone, in %LOCALAPPDATA%\Programs\Raylith Editor, and asks for no
# administrator. To take it off again: Settings > Apps. A Mac and Linux have install.sh.
#
# RAYLITH_INSTALL_VERSION installs that version (26.53.28) and not the newest.
# RAYLITH_INSTALL_DOWNLOAD leaves the checked setup.exe in that folder and doesn't run it:
# Raylith updates itself with its own copy of this, and has to close before the setup runs.
#
# Windows PowerShell 5.1 reads this as the system's own code page: plain ASCII only.
& {
    $ErrorActionPreference = 'Stop'
    $version = "$env:RAYLITH_INSTALL_VERSION"
    $releases = 'https://github.com/kaioker/raylith/releases'

    # The public half of Raylith's release key (cargo xtask release-key).
    $key = @'
-----BEGIN PUBLIC KEY-----
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEI7ux58eAHYsbS5z7LKzpLdKpWAK+
Ivh6bbVBTaR0mgtZUWpv9FUMa0MlpCnTaPVA3dgqj2GjdHeBAS7k+D5igA==
-----END PUBLIC KEY-----
'@

    # By .NET: Get-FileHash goes missing from a PowerShell 5.1 that was started by a 7.
    function Get-Sum($file) {
        return , [Security.Cryptography.SHA256]::Create().ComputeHash([IO.File]::ReadAllBytes($file))
    }

    # Whether $signature (two numbers, as openssl writes them) is the release key's for $file.
    function Test-Signature($file, $signature) {
        $der = [IO.File]::ReadAllBytes($signature)
        $raw = New-Object byte[] 64
        $at = 2
        foreach ($half in 0, 32) {
            $size = $der[$at + 1]
            $start = $at + 2
            $at = $start + $size
            # 32 bytes each: without the zero in front of some, and with the ones left out of others
            while ($size -gt 32) { $start++; $size-- }
            [Array]::Copy($der, $start, $raw, $half + 32 - $size, $size)
        }
        $spki = [Convert]::FromBase64String((($key -split "`n" | Where-Object { $_ -notlike '-----*' }) -join '').Trim())
        # "ECS1" and 32: a P-256 key, whose point is the last 64 bytes
        $blob = [byte[]](0x45, 0x43, 0x53, 0x31, 32, 0, 0, 0) + [byte[]]$spki[-64..-1]
        $public = [Security.Cryptography.CngKey]::Import($blob, [Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)
        return (New-Object Security.Cryptography.ECDsaCng $public).VerifyHash((Get-Sum $file), $raw)
    }

    # A file of the release, into $tmp. One that stalls for a minute is given up on.
    function Get-File($name, $how) {
        & curl.exe -fL $how --connect-timeout 20 --speed-limit 1000 --speed-time 60 -o "$tmp\$name" "$from/$name"
        return $LASTEXITCODE -eq 0
    }

    function Install-Raylith {
        if (-not [Environment]::Is64BitOperatingSystem) { throw 'it needs a 64-bit Windows.' }
        if (-not (Get-Command curl.exe -ErrorAction SilentlyContinue)) { throw 'this Windows is too old for it: it needs Windows 10 (1809) or later.' }
        if ($version -notmatch '^[0-9.]*$') { throw "`"$version`" isn't a version." }
        $from = if ($version) { "$releases/download/v$version" } else { "$releases/latest/download" }

        if (-not ((Get-File 'SHA256SUMS' '-sS') -and (Get-File 'SHA256SUMS.sig' '-sS'))) { throw "couldn't get the release. Check your connection to github.com and try again." }
        $signed = try { Test-Signature "$tmp\SHA256SUMS" "$tmp\SHA256SUMS.sig" } catch { $false }
        if (-not $signed) { throw "the release isn't signed with Raylith's key, so it may not be genuine." }

        # the version is in the name, so an old release can't be passed off as the one asked for
        $end = if ($version) { "-$version-windows-x64-setup.exe" } else { '-windows-x64-setup.exe' }
        $line = Get-Content "$tmp\SHA256SUMS" | Where-Object { $_.EndsWith($end) } | Select-Object -First 1
        if (-not $line) { throw 'the release has no build for Windows.' }
        $sum, $file = $line -split '\s+', 2
        if ($file -match '[\\/:]') { throw "the release's list of files is damaged." }

        Write-Host "Downloading $file..."
        if (-not (Get-File $file '--progress-bar')) { throw "the download didn't finish." }
        if ([BitConverter]::ToString((Get-Sum "$tmp\$file")).Replace('-', '') -ne $sum) { throw 'the download is damaged (its checksum is wrong).' }

        if ($env:RAYLITH_INSTALL_DOWNLOAD) {
            New-Item -ItemType Directory -Force $env:RAYLITH_INSTALL_DOWNLOAD | Out-Null
            Move-Item -Force "$tmp\$file" (Join-Path $env:RAYLITH_INSTALL_DOWNLOAD 'setup.exe')
            return
        }
        if (Get-Process raylith -ErrorAction SilentlyContinue) { throw 'Raylith is open. Quit it and try again.' }
        $setup = Start-Process "$tmp\$file" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
        if ($setup.ExitCode -ne 0) { throw "its setup stopped ($($setup.ExitCode))." }
        Write-Host "Installed Raylith Editor $(($file -split '-')[2]). It's in the Start menu."
    }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) "raylith-$([Guid]::NewGuid())"
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Install-Raylith
    } catch {
        [Console]::Error.WriteLine("Raylith wasn't installed: $($_.Exception.Message)")
        # typed into a window, `exit` would close it
        if ($PSCommandPath) { exit 1 }
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}
