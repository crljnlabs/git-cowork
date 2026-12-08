# Installs or updates git-cowork on Windows from the newest GitHub release,
# like install.sh on Linux and the Mac app's one-line install. In PowerShell:
#
#   irm https://raw.githubusercontent.com/crljnlabs/git-cowork-linux/main/install.ps1 | iex
#
# Downloads the setup .exe, checks its checksum and runs it for this user
# (no administrator): %LOCALAPPDATA%\Programs\git-cowork, a Start menu entry,
# and `git cowork` on PATH. Downloaded this way, not in a browser, Windows
# doesn't mark the file, so SmartScreen shouldn't stop the unsigned installer.
# Running the same line again updates.
#
# Optional settings (environment variables):
#   GIT_COWORK_VERSION=0.2.0      a specific release instead of the newest
#   GIT_COWORK_REPO=owner/name    install from a fork
#
# Written for Windows PowerShell 5.1 as well as PowerShell 7.

function Install-GitCowork {
    $ErrorActionPreference = "Stop"
    # Invoke-WebRequest's progress bar makes downloads many times slower in 5.1.
    $ProgressPreference = "SilentlyContinue"
    # GitHub needs TLS 1.2, which Windows PowerShell 5.1 doesn't always offer by itself.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = if ($env:GIT_COWORK_REPO) { $env:GIT_COWORK_REPO } else { "crljnlabs/git-cowork-linux" }
    # For testing against a local copy of the release files.
    $downloads = if ($env:GIT_COWORK_DOWNLOAD_BASE) { $env:GIT_COWORK_DOWNLOAD_BASE } else { "https://github.com/$repo/releases/download" }
    $api = if ($env:GIT_COWORK_API_BASE) { $env:GIT_COWORK_API_BASE } else { "https://api.github.com/repos/$repo" }

    if (-not [Environment]::Is64BitOperatingSystem) { throw "git-cowork needs 64-bit Windows." }

    # The list, not /releases/latest: that one leaves out pre-releases.
    $version = $env:GIT_COWORK_VERSION
    if (-not $version) {
        $releases = Invoke-RestMethod -UseBasicParsing "$api/releases?per_page=1"
        $version = @($releases)[0].tag_name
        if (-not $version) { throw "couldn't find a release of $repo." }
    }
    $version = $version -replace '^v', ''
    # It becomes part of URLs and file names, so only plain versions.
    if ($version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$') { throw "`"$version`" isn't a version number like 1.2.3." }

    $file = "git-cowork-$version-windows-x86_64-setup.exe"
    $work = Join-Path ([IO.Path]::GetTempPath()) ("git-cowork-install-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory $work | Out-Null
    try {
        Write-Host "-> Downloading $file"
        try {
            Invoke-WebRequest -UseBasicParsing "$downloads/v$version/$file" -OutFile "$work\$file"
            Invoke-WebRequest -UseBasicParsing "$downloads/v$version/$file.sha256" -OutFile "$work\$file.sha256"
        } catch {
            throw "download failed: $downloads/v$version/$file ($($_.Exception.Message))"
        }
        $want = ((Get-Content "$work\$file.sha256" -TotalCount 1) -split '\s+')[0].ToLowerInvariant()
        $got = (Get-FileHash -Algorithm SHA256 "$work\$file").Hash.ToLowerInvariant()
        if (-not $want -or $want -ne $got) { throw "checksum doesn't match; the download is damaged. Try again." }

        Write-Host "-> Installing git-cowork $version"
        # Only the PATH task: no desktop shortcut. A running git-cowork is closed first.
        $setup = Start-Process "$work\$file" -Wait -PassThru -ArgumentList @(
            "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "/TASKS=path", "/CLOSEAPPLICATIONS")
        if ($setup.ExitCode -ne 0) { throw "the installer failed (exit code $($setup.ExitCode))." }
    } finally {
        Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    }

    $dir = Join-Path $env:LOCALAPPDATA "Programs\git-cowork"
    Write-Host "OK git-cowork $version installed in $dir"
    Write-Host "   Start it from the Start menu, or with: git cowork open"
    Write-Host "   (open a new terminal first, so it sees the new PATH)"
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
        Write-Host "   git-cowork needs git: https://git-scm.com/download/win or  winget install Git.Git"
    }
}

Install-GitCowork
