<# Per-user Explorer thumbnail handler. Called by register.ps1. Registration is
independent of the default app. Existing per-user PDF and effective photo handlers
are retained; removal only deletes our values and keys we created that are empty. #>
param([string]$Exe, [switch]$Remove)
$ErrorActionPreference = 'Stop'
$extensionId = '{e357fccd-a995-4576-b01f-234630154e96}'
$legacyId = '{bb2e617c-0920-11d1-9a0b-00c04fc2d6c1}'
$classId = '{b971c38a-ff20-46a7-93b4-a19cee440059}'
$owner = 'Skyleaf.ExplorerThumbnail/1'
$types = '.pdf','.tif','.tiff','.webp','.ico','.heic','.heif','.avif'

if (-not ('Skyleaf.ThumbnailAssociations' -as [type])) {
    Add-Type -Namespace Skyleaf -Name ThumbnailAssociations -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shlwapi.dll", CharSet=System.Runtime.InteropServices.CharSet.Unicode)]
private static extern int AssocQueryStringW(int flags, int kind, string association, string extra, System.Text.StringBuilder result, ref uint size);
public static string Handler(string extension, string kind) {
    uint size=512; var result=new System.Text.StringBuilder((int)size);
    return AssocQueryStringW(0,16,extension,kind,result,ref size)==0 ? result.ToString() : null;
}
[System.Runtime.InteropServices.DllImport("shell32.dll")]
public static extern void SHChangeNotify(int eventId, uint flags, System.IntPtr a, System.IntPtr b);
'@
}
$hive = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,[Microsoft.Win32.RegistryView]::Registry64)
$classes = $hive.OpenSubKey('Software\Classes',$true)
$classPath = "CLSID\$classId"
function Test-SubKey([string]$path) {
    $key = $classes.OpenSubKey($path)
    if ($null -eq $key) { return $false }
    $key.Dispose()
    return $true
}
function Remove-Empty([string]$path) {
    $key = $classes.OpenSubKey($path)
    if ($null -eq $key) { return }
    try { $empty = ($key.SubKeyCount -eq 0 -and $key.ValueCount -eq 0) } finally { $key.Dispose() }
    if ($empty) { $classes.DeleteSubKey($path,$false) }
}
function Clear-IfEqual($key, [string]$name, [string]$expected) {
    if ($key.GetValue($name,$null) -eq $expected) { $key.DeleteValue($name,$false) }
}
$class = $classes.OpenSubKey($classPath, $true)
try {
    if ($class -and $class.GetValue('Owner','') -ne $owner) {
        if (-not $Remove) { throw 'The thumbnail class ID is already in use.' }
        return
    }
    if ($Remove) {
        if (-not $class) { return }
        foreach ($ext in $types) {
            $record = $class.GetValue("Created$ext",$null)
            if ($null -eq $record) { continue }
            $path = "$ext\ShellEx\$extensionId"
            $key = $classes.OpenSubKey($path,$true)
            if ($key) {
                try { Clear-IfEqual $key '' $classId } finally { $key.Dispose() }
                Remove-Empty $path
            }
            if ($record -band 2) { Remove-Empty "$ext\ShellEx" }
            if ($record -band 1) { Remove-Empty $ext }
            $class.DeleteValue("Created$ext",$false)
        }
        $serverPath = "$classPath\InprocServer32"
        $server = $classes.OpenSubKey($serverPath,$true)
        if ($server) {
            try {
                Clear-IfEqual $server '' ($class.GetValue('ServerPath',''))
                Clear-IfEqual $server 'ThreadingModel' 'Free'
            } finally { $server.Dispose() }
            Remove-Empty $serverPath
        }
        Clear-IfEqual $class '' 'Skyleaf thumbnail provider'
        $class.DeleteValue('ServerPath',$false)
        $class.DeleteValue('Owner',$false)
        $class.Dispose()
        $class = $null
        Remove-Empty $classPath
    } else {
        $dir = Split-Path (Resolve-Path -LiteralPath $Exe).Path
        $dll = (Resolve-Path -LiteralPath (Join-Path $dir 'skyleaf_thumbnail.dll')).Path
        foreach ($file in 'skyleaf-thumbnail-worker.exe','pdfium.dll') {
            if (-not (Test-Path -LiteralPath (Join-Path $dir $file) -PathType Leaf)) { throw "Missing thumbnail component: $file" }
        }
        if (-not $class) { $class = $classes.CreateSubKey($classPath) }
        $class.SetValue('Owner',$owner)
        $class.SetValue('ServerPath',$dll)
        $class.SetValue('','Skyleaf thumbnail provider')
        $server = $classes.CreateSubKey("$classPath\InprocServer32")
        try { $server.SetValue('',$dll); $server.SetValue('ThreadingModel','Free') } finally { $server.Dispose() }
        foreach ($ext in $types) {
            $path = "$ext\ShellEx\$extensionId"
            if (Test-SubKey $path) { continue }
            if ($ext -ne '.pdf') {
                if ([Skyleaf.ThumbnailAssociations]::Handler($ext,$extensionId) -or
                    [Skyleaf.ThumbnailAssociations]::Handler($ext,$legacyId)) { continue }
                # ICO files are their own icons when the stock icon handler is used.
                if ($ext -eq '.ico') {
                    $icon = [Microsoft.Win32.Registry]::GetValue('HKEY_CLASSES_ROOT\icofile\DefaultIcon','','')
                    if ($icon -like '*%1*') { continue }
                }
            }
            $record = 0
            if (-not (Test-SubKey $ext)) { $record += 1 }
            if (-not (Test-SubKey "$ext\ShellEx")) { $record += 2 }
            $class.SetValue("Created$ext",$record,[Microsoft.Win32.RegistryValueKind]::DWord)
            $key = $classes.CreateSubKey($path)
            try { $key.SetValue('',$classId) } finally { $key.Dispose() }
        }
    }
    [Skyleaf.ThumbnailAssociations]::SHChangeNotify(0x08000000,0,[IntPtr]::Zero,[IntPtr]::Zero)
} finally {
    if ($class) { $class.Dispose() }
    $classes.Dispose()
    $hive.Dispose()
}
