# Get the latest Omaportal for this computer and install it for this account. It runs on
# Windows 11, and needs neither an administrator nor a compiler:
#
#   irm @RELEASES@/latest/download/install.ps1 | iex
#
# "omaportal update" does the same later, for your other computers as well. Packages have
# this file, too. There it installs the version that it came with, and -Uninstall removes it.
param([switch]$Uninstall)

# As a block, so that nothing starts before all of it has arrived, and nothing stays behind.
& {
    param([string]$Here, [bool]$Uninstall)
    $ErrorActionPreference = 'Stop'
    $folder = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\Omaportal'
    $menu = [Environment]::GetFolderPath('Programs')
    $entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Omaportal'

    function Get-Package([string]$Into) {
        $releases = if ($env:OMAPORTAL_RELEASES) { $env:OMAPORTAL_RELEASES } else { '@RELEASES@' }
        # A program for another processor would only hear about that one.
        $system = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
        $machine = @{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$system.PROCESSOR_ARCHITECTURE]
        $sums = curl.exe -fsSL "$releases/latest/download/SHA256SUMS"
        if ($LASTEXITCODE) { throw "Cannot get $releases/latest/download/SHA256SUMS" }
        $sum = $sums | Select-String "^(\w{64})  (omaportal-[0-9.]+-windows-$machine)\.tar\.gz$" | Select-Object -First 1
        if (-not $machine -or -not $sum) { throw "There is no package for this computer's processor." }
        $digest, $name = $sum.Matches[0].Groups[1, 2].Value
        Write-Host "Getting $name"
        curl.exe -fsSL -o "$Into\package.tar.gz" "$releases/latest/download/$name.tar.gz"
        if ($LASTEXITCODE) { throw "Cannot get $releases/latest/download/$name.tar.gz" }
        if ((Get-FileHash "$Into\package.tar.gz" -Algorithm SHA256).Hash -ne $digest) { throw 'The download is damaged. Try again.' }
        tar.exe -xzf "$Into\package.tar.gz" -C $Into
        if ($LASTEXITCODE) { throw 'Could not unpack the download.' }
        "$Into\$name"
    }

    # The folders in which Windows looks for commands, as they were written.
    function Set-Commands([scriptblock]$Change) {
        $environment = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        $before = @($environment.GetValue('Path', '', 'DoNotExpandEnvironmentNames') -split ';' -ne '')
        $after = @(& $Change $before)
        if ("$before" -ne "$after") {
            $environment.SetValue('Path', $after -join ';', 'ExpandString')
            # Changes nothing, but tells everybody to look again.
            [Environment]::SetEnvironmentVariable('OMAPORTAL_PATH', $null, 'User')
        }
    }

    # What answers other computers goes on for a while after they have asked. It says nothing
    # if it isn't there.
    function Stop-Answers {
        $ErrorActionPreference = 'Continue'
        if (Test-Path "$folder\omaportal-host.exe") { & "$folder\omaportal-host.exe" --bridge retire 2>$null }
    }

    function Remove-Old {
        Get-ChildItem $folder -Filter *.old | Remove-Item -Force -ErrorAction SilentlyContinue
    }

    function Install-Package([string]$From) {
        New-Item -ItemType Directory -Force $folder | Out-Null
        Remove-Old
        $files = (Get-ChildItem $From -File).Name
        foreach ($name in $files) { Copy-Item "$From\$name" "$folder\$name.new" -Force }
        Stop-Answers
        foreach ($name in $files) {
            # Programs that run can't be replaced, but they can get out of the way.
            if (Test-Path "$folder\$name") { Move-Item "$folder\$name" "$folder\$name.$PID.old" -Force }
            Move-Item "$folder\$name.new" "$folder\$name"
        }
        Remove-Old

        & "$folder\omaportal.exe" --in-the-start-menu
        if ($LASTEXITCODE) { throw 'Could not add Omaportal to the Start menu.' }
        Set-Commands { param($before) if ($before -contains $folder) { $before } else { $before + $folder } }
        if (($env:Path -split ';') -notcontains $folder) { $env:Path += ";$folder" }

        $version = ((Get-Content "$folder\version") -split ' ')[0]
        New-Item $entry -Force | Out-Null
        $about = @{
            DisplayName = 'Omaportal'
            DisplayVersion = $version
            DisplayIcon = "$folder\omaportal-launcher.exe"
            InstallLocation = $folder
            UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$folder\install.ps1`" -Uninstall"
            NoModify = 1
            NoRepair = 1
            EstimatedSize = [int]((Get-ChildItem $folder -File | Measure-Object Length -Sum).Sum / 1KB)
        }
        foreach ($name in $about.Keys) { Set-ItemProperty $entry $name $about[$name] }

        Write-Host "Installed Omaportal $version. Open it from the Start menu, or run omaportal setup to connect another computer."
        Write-Host 'To open the windows of this one elsewhere, run omaportal share.'
        if (-not (Get-Command ssh.exe -ErrorAction SilentlyContinue)) {
            Write-Host 'It also needs the OpenSSH Client. Add it in the settings of Windows, under Optional features.'
        }
        if (-not (Test-Path "$([Environment]::SystemDirectory)\mfplat.dll")) {
            Write-Host 'This Windows has no video. Add the Media Feature Pack in its settings, under Optional features.'
        }
    }

    function Uninstall-Package {
        Stop-Answers
        if (Get-Process | Where-Object { $_.Path -like "$folder\*" }) { throw 'Close the windows of Omaportal first.' }
        # What people have pinned doesn't work anymore, either.
        $shell = New-Object -ComObject WScript.Shell
        Get-ChildItem $menu -Filter *.lnk | Where-Object { $shell.CreateShortcut($_.FullName).TargetPath -like "$folder\*" } | Remove-Item
        Set-Commands { param($before) $before -ne $folder }
        $sockets = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'omaportal\run'
        Remove-Item 'HKCU:\Software\Classes\AppUserModelId\io.github.unayung.omaportal', $sockets -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item $folder -Recurse -Force
        # As long as something is left, people can try again.
        Remove-Item $entry -Recurse -Force -ErrorAction SilentlyContinue
        Write-Host 'Removed Omaportal. Kept its settings and your SSH configuration.'
    }

    $own = $Here -and (Test-Path "$Here\omaportal.exe")
    $download = Join-Path ([IO.Path]::GetTempPath()) "omaportal-$PID"
    try {
        if ($Uninstall) { Uninstall-Package }
        elseif ($own) { Install-Package $Here }
        else {
            New-Item -ItemType Directory -Force $download | Out-Null
            Install-Package (Get-Package $download)
        }
    } catch {
        # Only the reason. Where in this file means nothing to anybody.
        [Console]::Error.WriteLine($_.Exception.Message)
        if ($Uninstall) { [void](Read-Host 'Press Enter to close this window') }
        if ($own) { exit 1 }
    } finally {
        if (Test-Path $download) { Remove-Item $download -Recurse -Force }
    }
} $PSScriptRoot $Uninstall
