<#
Registers Skyleaf for the current user (no admin rights): it appears under "Open with" for PDFs and photos
and in Settings > Apps > Default apps, and gets a Start menu shortcut. Windows lets only the
person choose the default app, so at the end it opens Skyleaf's page in Default apps for that.

    powershell -File tools\register.ps1 [-Exe path\to\skyleaf.exe]    # register
    powershell -File tools\register.ps1 -Remove                         # undo all of it

Everything goes under HKCU\Software (Classes\Skyleaf.PDF, Classes\Applications\skyleaf.exe,
Classes\.pdf\OpenWithProgids, Skyleaf\Capabilities, RegisteredApplications) plus the shortcut.
#>
param([string]$Exe = "$env:LOCALAPPDATA\Programs\Skyleaf\skyleaf.exe", [switch]$Remove, [switch]$NoSettings)

$classes = 'HKCU:\Software\Classes'
$progId = 'Skyleaf.PDF'
$imageId = 'Skyleaf.Image'
$associations = @{ '.pdf' = $progId }
foreach ($ext in '.jpg','.jpeg','.jpe','.jfif','.png','.gif','.bmp','.dib','.tif','.tiff','.webp','.ico','.heic','.heif','.avif') {
    $associations[$ext] = $imageId
}
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Skyleaf.lnk'

Add-Type -Namespace Skyleaf -Name Shell -MemberDefinition '[DllImport("shell32.dll")] public static extern void SHChangeNotify(int e, uint f, System.IntPtr a, System.IntPtr b);'

if ($Remove) {
    Remove-Item "$classes\$progId" -Recurse -ErrorAction SilentlyContinue
    Remove-Item "$classes\$imageId" -Recurse -ErrorAction SilentlyContinue
    Remove-Item "$classes\Applications\skyleaf.exe" -Recurse -ErrorAction SilentlyContinue
    foreach ($ext in $associations.Keys) {
        Remove-ItemProperty "$classes\$ext\OpenWithProgids" -Name $associations[$ext] -ErrorAction SilentlyContinue
    }
    Remove-Item 'HKCU:\Software\Skyleaf' -Recurse -ErrorAction SilentlyContinue
    Remove-ItemProperty 'HKCU:\Software\RegisteredApplications' -Name 'Skyleaf' -ErrorAction SilentlyContinue
    Remove-Item $shortcut -ErrorAction SilentlyContinue
    [Skyleaf.Shell]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
    'Skyleaf unregistered.'
    return
}

$Exe = (Resolve-Path $Exe).Path
$open = "`"$Exe`" `"%1`""
$icon = "`"$Exe`",0"

function Set-Key($path, $values) {
    # (New-Item -Force on a key that exists would empty it: shared keys such as OpenWithProgids
    # and RegisteredApplications hold other apps' entries, so only missing keys are made)
    if (-not (Test-Path $path)) { New-Item $path -Force | Out-Null }
    foreach ($k in $values.Keys) { New-ItemProperty $path -Name $k -Value $values[$k] -PropertyType String -Force | Out-Null }
}

# the file type Skyleaf offers for .pdf
Set-Key "$classes\$progId" @{ '(default)' = 'PDF Document'; 'FriendlyTypeName' = 'PDF Document' }
Set-Key "$classes\$progId\DefaultIcon" @{ '(default)' = $icon }
Set-Key "$classes\$progId\shell\open\command" @{ '(default)' = $open }
Set-Key "$classes\$progId\Application" @{ 'ApplicationName' = 'Skyleaf'; 'ApplicationIcon' = $icon }
Set-Key "$classes\$imageId" @{ '(default)' = 'Photo'; 'FriendlyTypeName' = 'Photo' }
Set-Key "$classes\$imageId\DefaultIcon" @{ '(default)' = $icon }
Set-Key "$classes\$imageId\shell\open\command" @{ '(default)' = $open }
Set-Key "$classes\$imageId\Application" @{ 'ApplicationName' = 'Skyleaf'; 'ApplicationIcon' = $icon }
$supported = @{}
foreach ($ext in $associations.Keys) {
    $typeId = $associations[$ext]
    Set-Key "$classes\$ext\OpenWithProgids" @{ $typeId = '' }
    $supported[$ext] = ''
}

# the app itself, for "Open with"
Set-Key "$classes\Applications\skyleaf.exe" @{ 'FriendlyAppName' = 'Skyleaf' }
Set-Key "$classes\Applications\skyleaf.exe\SupportedTypes" $supported
Set-Key "$classes\Applications\skyleaf.exe\DefaultIcon" @{ '(default)' = $icon }
Set-Key "$classes\Applications\skyleaf.exe\shell\open\command" @{ '(default)' = $open }

# Default apps in Settings
Set-Key 'HKCU:\Software\Skyleaf\Capabilities' @{ 'ApplicationName' = 'Skyleaf'; 'ApplicationDescription' = 'PDF reader and photo viewer'; 'ApplicationIcon' = $icon }
Set-Key 'HKCU:\Software\Skyleaf\Capabilities\FileAssociations' $associations
Set-Key 'HKCU:\Software\RegisteredApplications' @{ 'Skyleaf' = 'Software\Skyleaf\Capabilities' }

# Start menu
$ws = New-Object -ComObject WScript.Shell
$lnk = $ws.CreateShortcut($shortcut)
$lnk.TargetPath = $Exe
$lnk.WorkingDirectory = Split-Path $Exe
$lnk.IconLocation = "$Exe,0"
$lnk.Description = 'PDF reader and photo viewer'
$lnk.Save()

[Skyleaf.Shell]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)  # file associations changed
"Skyleaf registered: $Exe"
if (-not $NoSettings) { Start-Process 'ms-settings:defaultapps?registeredAppUser=Skyleaf' }
