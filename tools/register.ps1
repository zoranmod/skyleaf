<#
Registers Skyleaf for the current user (no admin rights): it appears under "Open with" for PDFs, photos and text files
and in Settings > Apps > Default apps, and gets a Start menu shortcut. Windows lets only the
person choose the default app, so at the end it opens Skyleaf's page in Default apps for that.

    powershell -File tools\register.ps1 [-Exe path\to\skyleaf.exe]    # register
    powershell -File tools\register.ps1 -Remove                         # undo all of it
    powershell -File tools\register.ps1 -ShellOnly [-Remove]             # thumbnails and Print with Skyleaf

Everything goes under HKCU\Software (Classes\Skyleaf.PDF, Classes\Applications\skyleaf.exe,
Classes\.pdf\OpenWithProgids, Skyleaf\Capabilities, RegisteredApplications) plus the shortcut.
#>
param([string]$Exe = "$env:LOCALAPPDATA\Programs\Skyleaf\skyleaf.exe", [switch]$Remove, [switch]$NoSettings, [switch]$ShellOnly)

$ErrorActionPreference = 'Stop'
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

# Explorer builds its selection menu from the association array of the selected files.
# Give each supported extension the same verb and drop target, independent of its default app.
$printClass = '{C84B84A6-86EB-49BD-8EC7-6459405C3E79}'
$prefix = 'Software\Classes'
$serverKey = "$prefix\CLSID\$printClass"
$oldVerb = "$prefix\*\shell\Skyleaf.Print"
$oldParents = "$prefix\*\shell","$prefix\*","$prefix\CLSID"
$owner = 'Skyleaf.Print'
$userKeys = [Microsoft.Win32.RegistryKey]::OpenBaseKey('CurrentUser','Registry64')
$base = "$prefix\SystemFileAssociations"
$verbs = @($associations.Keys | Sort-Object | ForEach-Object { "$base\$_\shell\Skyleaf.Print" })

function Read-KeyValue($path,$name) {
    $key = $userKeys.OpenSubKey($path)
    if ($key) { try { return $key.GetValue($name) } finally { $key.Dispose() } }
}
function Test-Key($path) {
    $key = $userKeys.OpenSubKey($path)
    if (!$key) { return $false }
    $key.Dispose()
    return $true
}
function Write-Key($path,[hashtable]$values) {
    $key = $userKeys.CreateSubKey($path)
    try { foreach ($item in $values.GetEnumerator()) { $key.SetValue($item.Key,$item.Value) } }
    finally { $key.Dispose() }
}
function Clear-Key($path,[string[]]$names) {
    $key = $userKeys.OpenSubKey($path,$true)
    if (!$key) { return }
    try {
        foreach ($name in $names) { $key.DeleteValue($name,$false) }
        $empty = !$key.ValueCount -and !$key.SubKeyCount
    } finally { $key.Dispose() }
    if ($empty) { $userKeys.DeleteSubKey($path,$false) }
}
function Remove-PrintVerb($path) {
    if ((Read-KeyValue $path 'SkyleafOwner') -cne $owner) { return }
    if ((Read-KeyValue "$path\DropTarget" 'CLSID') -eq $printClass) {
        Clear-Key "$path\DropTarget" @('CLSID')
    }
    Clear-Key $path @('','MUIVerb','MultiSelectModel','Icon','AppliesTo','CreatedParents','SkyleafOwner')
}
# Only the known ancestor paths are ever eligible for cleanup. Record absence before creating
# any keys so repeated registration and the migration from the wildcard verb stay reversible.
$parents = @($oldParents) + @($base) + @($associations.Keys | ForEach-Object { "$base\$_"; "$base\$_\shell" })
$created = @((Read-KeyValue $serverKey 'PrintCreatedParents') | Where-Object { $_ -and $parents -contains $_ })
if ((Read-KeyValue $oldVerb 'SkyleafOwner') -ceq $owner) {
    $bits = [int](Read-KeyValue $oldVerb 'CreatedParents')
    for ($i=0; $i -lt $oldParents.Count; $i++) {
        if ($bits -band (1 -shl $i)) { $created += $oldParents[$i] }
    }
}
if (!$Remove) {
    $Exe = (Resolve-Path -LiteralPath $Exe -ErrorAction Stop).Path
    foreach ($path in @($serverKey) + $verbs) {
        if ((Test-Key $path) -and (Read-KeyValue $path 'SkyleafOwner') -cne $owner) { throw "Another registration already uses $path." }
    }
    $created += @($parents | Where-Object { $_ -notin $oldParents[0..1] -and !(Test-Key $_) })
    & "$PSScriptRoot\thumbnail-registration.ps1" -Exe $Exe
    Write-Key $serverKey @{ ''='Skyleaf print selection'; SkyleafOwner=$owner; PrintCreatedParents=[string[]]@($created | Sort-Object -Unique) }
    Write-Key "$serverKey\LocalServer32" @{ ''=('"{0}" --print-drop-target' -f $Exe); ServerExecutable=$Exe }
    foreach ($path in $verbs) {
        Write-Key $path @{ ''='Print with Skyleaf'; MUIVerb='Print with Skyleaf'; MultiSelectModel='Player'; Icon=('"{0}",0' -f $Exe); SkyleafOwner=$owner }
        Write-Key "$path\DropTarget" @{ CLSID=$printClass }
    }
    Remove-PrintVerb $oldVerb
    # The shared wildcard branch may already have become empty during migration.
    foreach ($path in $oldParents[0..1]) { if ($created -contains $path) { Clear-Key $path @() } }
} else {
    & "$PSScriptRoot\thumbnail-registration.ps1" -Remove
    foreach ($path in $verbs + $oldVerb) { Remove-PrintVerb $path }
    if ((Read-KeyValue $serverKey 'SkyleafOwner') -ceq $owner) {
        Clear-Key "$serverKey\LocalServer32" @('','ServerExecutable')
        Clear-Key $serverKey @('','SkyleafOwner','PrintCreatedParents')
    }
    foreach ($path in ($created | Sort-Object Length -Descending)) { Clear-Key $path @() }
}
$userKeys.Dispose()
if ($ShellOnly) {
    [Skyleaf.Shell]::SHChangeNotify(0x08000000, 0x1000, [IntPtr]::Zero, [IntPtr]::Zero)
    return
}

# Text is offered only for opening, never for PDF thumbnails or the print verb.
$textId = 'Skyleaf.Text'
foreach ($ext in '.txt','.md','.log') { $associations[$ext] = $textId }

if ($Remove) {
    # Leave another copy's startup entry and the user's reminder files alone.
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    # (Get-ItemPropertyValue throws for a missing value whatever -ErrorAction says)
    $entry = (Get-ItemProperty -LiteralPath $runKey -ErrorAction SilentlyContinue).'Skyleaf Reminders'
    if ($entry -eq ('"{0}" --reminders' -f [IO.Path]::GetFullPath($Exe))) {
        Remove-ItemProperty -LiteralPath $runKey -Name 'Skyleaf Reminders'
    }
    Remove-Item "$classes\$textId" -Recurse -ErrorAction SilentlyContinue
    Remove-Item "$classes\$progId" -Recurse -ErrorAction SilentlyContinue
    Remove-Item "$classes\$imageId" -Recurse -ErrorAction SilentlyContinue
    Remove-Item "$classes\Applications\skyleaf.exe" -Recurse -ErrorAction SilentlyContinue
    foreach ($ext in $associations.Keys) {
        Remove-ItemProperty "$classes\$ext\OpenWithProgids" -Name $associations[$ext] -ErrorAction SilentlyContinue
    }
    Remove-Item 'HKCU:\Software\Skyleaf' -Recurse -ErrorAction SilentlyContinue
    Remove-ItemProperty 'HKCU:\Software\RegisteredApplications' -Name 'Skyleaf' -ErrorAction SilentlyContinue
    Remove-Item $shortcut -ErrorAction SilentlyContinue
    [Skyleaf.Shell]::SHChangeNotify(0x08000000, 0x1000, [IntPtr]::Zero, [IntPtr]::Zero)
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
Set-Key "$classes\$textId" @{ '(default)' = 'Text Document'; 'FriendlyTypeName' = 'Text Document' }
Set-Key "$classes\$textId\DefaultIcon" @{ '(default)' = $icon }
Set-Key "$classes\$textId\shell\open\command" @{ '(default)' = $open }
Set-Key "$classes\$textId\Application" @{ 'ApplicationName' = 'Skyleaf'; 'ApplicationIcon' = $icon }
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
Set-Key 'HKCU:\Software\Skyleaf\Capabilities' @{ 'ApplicationName' = 'Skyleaf'; 'ApplicationDescription' = 'PDFs, photos and notes'; 'ApplicationIcon' = $icon }
Set-Key 'HKCU:\Software\Skyleaf\Capabilities\FileAssociations' $associations
Set-Key 'HKCU:\Software\RegisteredApplications' @{ 'Skyleaf' = 'Software\Skyleaf\Capabilities' }

# Start menu
$ws = New-Object -ComObject WScript.Shell
$lnk = $ws.CreateShortcut($shortcut)
$lnk.TargetPath = $Exe
$lnk.WorkingDirectory = Split-Path $Exe
$lnk.IconLocation = "$Exe,0"
$lnk.Description = 'PDFs, photos and notes'
$lnk.Save()

[Skyleaf.Shell]::SHChangeNotify(0x08000000, 0x1000, [IntPtr]::Zero, [IntPtr]::Zero)  # file associations changed
"Skyleaf registered: $Exe"
if (-not $NoSettings) { Start-Process 'ms-settings:defaultapps?registeredAppUser=Skyleaf' }
