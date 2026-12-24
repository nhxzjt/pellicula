# Install Pellicula and everything it uses on Windows, then try it out:
#
#   irm https://raw.githubusercontent.com/nhxzjt/pellicula/main/installer/install.ps1 | iex
#
# Downloads the installer of the latest release, checks it against
# SHA256SUMS and runs it for the current user. Needs no administrator.
# With PELLICULA_FROM set to a folder, takes both files from there.
& {
    $ErrorActionPreference = 'Stop'
    $repo = 'nhxzjt/pellicula'
    $curl = "$env:SystemRoot\System32\curl.exe"
    $scratch = Join-Path ([IO.Path]::GetTempPath()) "pellicula-$([guid]::NewGuid())"
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'Pellicula needs 64-bit Windows.' }
    New-Item -ItemType Directory $scratch | Out-Null
    try {
        Write-Host 'Getting the latest Pellicula...'
        if ($env:PELLICULA_FROM) {
            Copy-Item "$env:PELLICULA_FROM\SHA256SUMS", "$env:PELLICULA_FROM\*-windows-setup.exe" $scratch
        } else {
            $url = "https://github.com/$repo/releases/latest/download"
            $get = '--fail', '--location', '--proto', '=https', '--tlsv1.2', '--retry', '3', '--silent'
            & $curl @get --output "$scratch\SHA256SUMS" "$url/SHA256SUMS"
            if ($LASTEXITCODE -eq 0) {
                $name = (Select-String '\S+-windows-setup\.exe$' "$scratch\SHA256SUMS").Matches[0].Value
                & $curl @get --output "$scratch\$name" "$url/$name"
            } elseif (Get-Command gh -ErrorAction SilentlyContinue) {
                # A private repository: ask through the GitHub command line.
                gh release download -R $repo -D $scratch -p SHA256SUMS -p '*-windows-setup.exe'
            }
            if ($LASTEXITCODE) { throw "cannot download the latest release of $repo" }
        }
        $setup = Get-Item "$scratch\*-windows-setup.exe"
        $sum = (Get-FileHash $setup.FullName -Algorithm SHA256).Hash
        if (-not (Select-String "^$sum\s+\*?$([regex]::Escape($setup.Name))$" "$scratch\SHA256SUMS")) {
            throw "$($setup.Name) does not match its checksum"
        }

        Write-Host 'Installing it with FFmpeg, yt-dlp and Deno...'
        $options = '/SILENT /SUPPRESSMSGBOXES /NORESTART /TASKS="tools"'
        $run = Start-Process $setup.FullName $options -Wait -PassThru
        if ($run.ExitCode) { throw "the installer failed ($($run.ExitCode))" }
    } finally {
        Remove-Item $scratch -Recurse -Force -ErrorAction SilentlyContinue
    }

    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{F0E42ABD-0C36-4592-B6A2-4BF2F9495A44}_is1'
    $folder = (Get-ItemProperty $key).InstallLocation.TrimEnd('\')
    # New terminals know the folder already; tell this one too.
    if (($env:PATH -split ';') -notcontains $folder) { $env:PATH += ";$folder" }
    & "$folder\pellicula.exe" doctor
    if ($LASTEXITCODE) { throw 'Pellicula is installed, but not everything works; see above.' }
    Write-Host "`nDone. Type pellicula to start, or pellicula -i for the app."
}
