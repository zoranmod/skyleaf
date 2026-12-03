<#
Registers Skyleaf for the current user (no admin rights): it appears under "Open with" for PDFs and photos
and in Settings > Apps > Default apps, and gets a Start menu shortcut. Windows lets only the
person choose the default app, so at the end it opens Skyleaf's page in Default apps for that.

    powershell -File tools\register.ps1 [-Exe path\to\skyleaf.exe]    # register
    powershell -File tools\register.ps1 -Remove                         # undo all of it
    powershell -File tools\register.ps1 -ShellOnly [-Remove]             # thumbnails and Print with Skyleaf

Everything goes under HKCU\Software (Classes\Skyleaf.PDF, Classes\Applications\skyleaf.exe,
Classes\.pdf\OpenWithProgids, Skyleaf\Capabilities, RegisteredApplications) plus the shortcut.
#>
param([string]$Exe = "$env:LOCALAPPDATA\Programs\Skyleaf\skyleaf.exe", [switch]$Remove, [switch]$NoSettings, [switch]$ShellOnly)

$classes = 'HKCU:\Software\Classes'
$progId = 'Skyleaf.PDF'
$imageId = 'Skyleaf.Image'
$associations = @{ '.pdf' = $progId }
foreach ($ext in '.jpg','.jpeg','.jpe','.jfif','.png','.gif','.bmp','.dib','.tif','.tiff','.webp','.ico','.heic','.heif','.avif') {
    $associations[$ext] = $imageId
}
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Skyleaf.lnk'

if (-not ('Skyleaf.Shell' -as [type])) {
    Add-Type -Namespace Skyleaf -Name Shell -MemberDefinition '[DllImport("shell32.dll")] public static extern void SHChangeNotify(int e, uint f, System.IntPtr a, System.IntPtr b);'
}

# One common verb also works when the selection mixes photo and PDF associations. Use the
# Registry API so the * class is literal; it must never expand into other applications' keys.
$printClass = '{C84B84A6-86EB-49BD-8EC7-6459405C3E79}'
$serverKey = "Software\Classes\CLSID\$printClass"
$verbKey = 'Software\Classes\*\shell\Skyleaf.Print'
$printParents = 'Software\Classes\*\shell','Software\Classes\*','Software\Classes\CLSID'
$userKeys = [Microsoft.Win32.Registry]::CurrentUser
$owner = 'Skyleaf.Print'
function Get-PrintKeyOwner([string]$path) {
    $key = $userKeys.OpenSubKey($path)
    if ($null -eq $key) { return $null }
    try { return [string]$key.GetValue('SkyleafOwner', '') }
    finally { $key.Dispose() }
}
function Set-PrintKey([string]$path, [hashtable]$entries) {
    $key = $userKeys.CreateSubKey($path)
    try { foreach ($entry in $entries.GetEnumerator()) { $key.SetValue($entry.Key, $entry.Value, 'String') } }
    finally { $key.Dispose() }
}
function Get-CreatedPrintParents {
    $verb = $userKeys.OpenSubKey($verbKey)
    if ($verb) {
        try { return [int]$verb.GetValue('CreatedParents', '0') }
        finally { $verb.Dispose() }
    }
    $flags = 0
    for ($i = 0; $i -lt $printParents.Count; $i++) {
        $key = $userKeys.OpenSubKey($printParents[$i])
        if ($key) { $key.Dispose() } else { $flags = $flags -bor (1 -shl $i) }
    }
    return $flags
}
function Remove-EmptyPrintParent([string]$path) {
    $key = $userKeys.OpenSubKey($path)
    if (!$key) { return }
    try { $empty = $key.ValueCount -eq 0 -and $key.SubKeyCount -eq 0 }
    finally { $key.Dispose() }
    if ($empty) { $userKeys.DeleteSubKey($path,$false) }
}

if (!$Remove) {
    $Exe = (Resolve-Path -LiteralPath $Exe -ErrorAction Stop).Path
    foreach ($path in $serverKey,$verbKey) {
        $previous = Get-PrintKeyOwner $path
        if ($null -ne $previous -and $previous -ne $owner) { throw "Another registration already uses $path." }
    }
    $createdParents = Get-CreatedPrintParents
    & "$PSScriptRoot\thumbnail-registration.ps1" -Exe $Exe
    $applies = ($associations.Keys | Sort-Object | ForEach-Object { 'System.FileExtension:="' + $_ + '"' }) -join ' OR '
    Set-PrintKey $serverKey @{ '' = 'Skyleaf print selection'; SkyleafOwner = $owner }
    Set-PrintKey "$serverKey\LocalServer32" @{ '' = ('"{0}" --print-drop-target' -f $Exe); ServerExecutable = $Exe }
    Set-PrintKey $verbKey @{ '' = 'Print with Skyleaf'; MUIVerb = 'Print with Skyleaf'; MultiSelectModel = 'Player'; AppliesTo = $applies; Icon = ('"{0}",0' -f $Exe); SkyleafOwner = $owner; CreatedParents = [string]$createdParents }
    Set-PrintKey "$verbKey\DropTarget" @{ CLSID = $printClass }
} else {
    $createdParents = if ((Get-PrintKeyOwner $verbKey) -ceq $owner) { Get-CreatedPrintParents } else { 0 }
    & "$PSScriptRoot\thumbnail-registration.ps1" -Remove
    foreach ($path in $verbKey,$serverKey) {
        if ((Get-PrintKeyOwner $path) -ceq $owner) { $userKeys.DeleteSubKeyTree($path, $false) }
    }
    for ($i = 0; $i -lt $printParents.Count; $i++) {
        if ($createdParents -band (1 -shl $i)) { Remove-EmptyPrintParent $printParents[$i] }
    }
}
if ($ShellOnly) {
    [Skyleaf.Shell]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
    return
}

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
