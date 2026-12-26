# The part of "omaportal setup" and "omaportal update" for another computer that runs
# Windows, sent there over SSH. "omaportal share" uses it on Windows itself. It has only
# ASCII, because consoles read everything else in their own ways.
param([string]$Step, [string]$Word, [switch]$Window)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
$own = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\Omaportal'
$ssh = Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'ssh'

function Get-State {
    $system = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
    "arch=$(@{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$system.PROCESSOR_ARCHITECTURE])"
    if (Test-Path "$own\omaportal-host.exe") {
        $version, $source = (Get-Content "$own\version") -split ' '
        "version=$version"
        "source=$source"
    }
}

# Installs the package of a release that is in this folder, which goes away then.
function Install-Package([string]$Folder) {
    try {
        $installer = (Get-ChildItem "$Folder\omaportal-*\install.ps1").FullName
        powershell.exe -NoProfile -InputFormat None -ExecutionPolicy Bypass -File $installer | Out-Null
        if ($LASTEXITCODE) { throw 'Omaportal is not installed.' }
    } finally {
        Remove-Item $Folder -Recurse -Force
    }
}

# Whether somebody is logged in, so that there is something to show.
function Get-Desktop {
    # Otherwise the first line of an error would end this step.
    $ErrorActionPreference = 'Continue'
    $said = "$(& "$own\omaportal-host.exe" --bridge status 2>&1)"
    if ($said -match 'capture=1') { 'desktop=yes' }
    elseif ($said -match 'capture=0|Nobody is logged in') { 'desktop=later' }
    else { throw "Omaportal does not work there. $said" }
}

# Lets in whoever has this key. Windows usually has one list for all administrators, which
# nobody else may change.
function Add-Key([string]$Key) {
    $me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    $administrator = $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    $config = Get-Content "$ssh\sshd_config" -ErrorAction SilentlyContinue
    $shared = $administrator -and ($config -match '^\s*AuthorizedKeysFile\s.*administrators_authorized_keys')
    $folder, $name = if ($shared) { $ssh, 'administrators_authorized_keys' } else { "$HOME\.ssh", 'authorized_keys' }
    New-Item -ItemType Directory -Force $folder | Out-Null
    $keys = if (Test-Path "$folder\$name") { [IO.File]::ReadAllText("$folder\$name") }
    $end = if ($keys -and -not $keys.EndsWith("`n")) { "`n" }
    [IO.File]::AppendAllText("$folder\$name", "$end$Key`n")
    if ($shared) { icacls.exe "$folder\$name" /inheritance:r /grant '*S-1-5-32-544:F' '*S-1-5-18:F' | Out-Null }
}

# Turns on SSH, which takes an administrator. Windows gets its server when somebody asks.
function Start-Server {
    if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
        Write-Host 'Getting the SSH server of Windows. This takes some minutes.'
        Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null
    }
    Start-Service sshd
    Set-Service sshd -StartupType Automatic
    if (-not (Get-NetFirewallRule -Name OpenSSH-Server-In-TCP -ErrorAction SilentlyContinue)) {
        $program = (Get-CimInstance Win32_Service -Filter "Name='sshd'").PathName.Trim('"')
        New-NetFirewallRule -Name OpenSSH-Server-In-TCP -DisplayName 'OpenSSH Server (sshd)' -Profile Private `
            -Direction Inbound -Protocol TCP -LocalPort 22 -Program $program -Action Allow | Out-Null
    }
}

# How others get here: the addresses, beginning with the one that leads to the internet,
# whether they find the SSH server of Windows there, and whether Windows lets them in.
function Get-Places {
    # Everybody who uses this computer can have a program answer while that server is off.
    $server = (Get-CimInstance Win32_Service -Filter "Name='sshd'").ProcessId
    $answers = (Get-NetTCPConnection -LocalPort 22 -State Listen -ErrorAction SilentlyContinue).OwningProcess
    if ($answers -and -not ($answers -ne $server)) { 'server=on' }
    $first = (Find-NetRoute -RemoteIPAddress 192.0.2.1 -ErrorAction SilentlyContinue).IPAddress
    $all = Get-NetIPAddress -AddressFamily IPv4 -AddressState Preferred |
        Where-Object { $_.InterfaceAlias -notlike 'vEthernet*' -and $_.IPAddress -notmatch '^(127|169\.254)\.' }
    @(@($first) + @($all.IPAddress) -ne $null | Select-Object -Unique) | ForEach-Object { "address=$_" }
    $open = (Get-NetFirewallRule -Name OpenSSH-Server-In-TCP -ErrorAction SilentlyContinue).Profile
    $public = Get-NetConnectionProfile | Where-Object { $_.NetworkCategory -eq 'Public' }
    if ($public -and "$open" -notmatch 'Any|Public') { "public=$($public[0].Name)" }
}

try {
    switch ($Step) {
        'probe' { Get-State }
        'install' { Install-Package $Word }
        'desktop' { Get-Desktop }
        'accept' { Add-Key $Word }
        'serve' { Start-Server }
        'places' { Get-Places }
        default { throw "Unknown step: $Step" }
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    # A window of its own would be gone before anybody could read that.
    if ($Window) { [void](Read-Host 'Press Enter to close this window') }
    exit 1
}
