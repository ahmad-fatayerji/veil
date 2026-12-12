param(
  [Parameter(Mandatory)][guid]$PreviewId,
  [Parameter(Mandatory)][string]$Installer,
  [Parameter(Mandatory)][string]$Binary,
  [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference = 'Stop'
$root = "Software\VeilPackagingPreview\$PreviewId"
$registry = [Microsoft.Win32.Registry]::CurrentUser
$base = Join-Path ([IO.Path]::GetTempPath()) "VeilPackagingPreview-$PreviewId"
$directory = Join-Path $base 'Veil'
$exe = Join-Path $directory 'veil-desktop.exe'
$uninstall = Join-Path $directory 'uninstall.exe'
$shortcut = Join-Path $directory 'Veil.lnk'
$arp = 'Microsoft\Windows\CurrentVersion\Uninstall\Veil'
$run = 'Microsoft\Windows\CurrentVersion\Run'
$markdown = 'Classes\dev.veil.desktop.Markdown'
$application = 'Classes\Applications\veil-desktop.exe'
$openWith = 'Classes\.md\OpenWithProgids'
$scheme = 'Classes\veil'
$location = 'veil\Veil'
$command = '"' + $exe + '" "%1"'
$icon = '"' + $exe + '",0'
$startup = '"' + $exe + '" --autostart'
$hash = (Get-FileHash -LiteralPath $Binary).Hash

function Assert-Equal($Actual, $Expected, $Label) {
  if (-not [object]::Equals($Actual, $Expected)) {
    throw "$Label expected [$Expected], got [$Actual]"
  }
}
function Read-PreviewValue($Path, $Name) {
  $key = $registry.OpenSubKey("$root\$Path")
  if ($null -eq $key) { return $null }
  try { return $key.GetValue($Name) } finally { $key.Dispose() }
}
function Write-PreviewValue($Path, $Name, $Value) {
  $key = $registry.CreateSubKey("$root\$Path")
  try { $key.SetValue($Name,$Value) } finally { $key.Dispose() }
}
function Invoke-Setup($Path, $Arguments, $Expected = 0) {
  $process = Start-Process -FilePath $Path -ArgumentList $Arguments -WindowStyle Hidden -PassThru
  if (!$process.WaitForExit(60000)) { throw "Timeout waiting for $Path" }
  Assert-Equal $process.ExitCode $Expected $Path
}
function Assert-Identity {
  Assert-Equal (Get-FileHash -LiteralPath $exe).Hash $hash 'Installed binary'
  $info = (Get-Item -LiteralPath $exe).VersionInfo
  Assert-Equal $info.ProductVersion $Version 'Product version'
  Assert-Equal $info.OriginalFilename 'veil-desktop.exe' 'Original filename'
  Assert-Equal $info.ProductName 'Veil' 'Product name'
  Assert-Equal (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath $exe 'Shortcut target'
  Assert-Equal (Read-PreviewValue $location '') $directory 'Remembered directory'
  $expected = @{
    MainBinaryName = 'veil-desktop.exe'
    DisplayName = 'Veil'
    DisplayIcon = '"' + $exe + '"'
    DisplayVersion = $Version
    Publisher = 'veil'
    InstallLocation = '"' + $directory + '"'
    UninstallString = '"' + $uninstall + '"'
    NoModify = 1
    NoRepair = 1
    EstimatedSize = [int][Math]::Ceiling((Get-Item -LiteralPath $Binary).Length / 1KB)
  }
  foreach ($name in $expected.Keys) {
    Assert-Equal (Read-PreviewValue $arp $name) $expected[$name] $name
  }
  Assert-Equal (Read-PreviewValue $scheme '') 'URL:veil protocol' 'Protocol name'
  Assert-Equal (Read-PreviewValue $scheme 'URL Protocol') '' 'URL handler'
  Assert-Equal (Read-PreviewValue $markdown '') 'Markdown document' 'File type'
  Assert-Equal (Read-PreviewValue "$markdown\shell\open" 'FriendlyAppName') 'Veil' 'Open with label'
  Assert-Equal (Read-PreviewValue $openWith 'dev.veil.desktop.Markdown') '' 'Open With'
  Assert-Equal (Read-PreviewValue $application 'FriendlyAppName') 'Veil' 'App name'
  Assert-Equal (Read-PreviewValue "$application\SupportedTypes" '.md') '' 'Supported types'
  foreach ($key in $scheme,$markdown) {
    Assert-Equal (Read-PreviewValue "$key\DefaultIcon" '') $icon "$key icon"
  }
  foreach ($key in $scheme,$markdown,$application) {
    Assert-Equal (Read-PreviewValue "$key\shell\open\command" '') $command "$key command"
  }
}

if ((Test-Path -LiteralPath $base) -or $registry.OpenSubKey($root)) { throw 'Preview ID already in use' }
Write-Host "Testing preview $PreviewId"
try {
  Write-PreviewValue 'Classes\.md' '' 'OtherEditor'
  Write-PreviewValue $openWith 'OtherEditor' ''
  # A passive update with no recorded install path must not perform a fresh install.
  Invoke-Setup $Installer '/P /UPDATE /R /ARGS' 2
  Assert-Equal (Test-Path -LiteralPath $exe) $false 'No fallback install'
  Write-PreviewValue $location '' $directory
  Invoke-Setup $Installer '/P /UPDATE /R /ARGS' 2
  Assert-Equal (Test-Path -LiteralPath $exe) $false 'Stale registry entry'
  Invoke-Setup $Installer '/S'
  Assert-Identity
  Assert-Equal (Read-PreviewValue $run 'Veil') $null 'Startup off on fresh install'
  # Model a prior installation at a custom path containing spaces.
  $custom = Join-Path $base 'Custom Veil'
  Move-Item -LiteralPath $directory -Destination $custom
  $directory = $custom
  $exe = Join-Path $directory 'veil-desktop.exe'
  $uninstall = Join-Path $directory 'uninstall.exe'
  $shortcut = Join-Path $directory 'Veil.lnk'
  $command = '"' + $exe + '" "%1"'
  $icon = '"' + $exe + '",0'
  $startup = '"' + $exe + '" --autostart'
  Write-PreviewValue $location '' $directory
  Write-PreviewValue $run 'Veil' $startup
  Write-PreviewValue $arp 'DisplayVersion' '1.0.1'
  $sentinel = Join-Path $directory 'keep-me.txt'
  Set-Content -LiteralPath $sentinel 'keep'
  # Change the old payload so a no-op copy cannot pass the replacement test.
  Set-Content -LiteralPath $exe 'old test payload'
  $locked = [IO.File]::Open($exe, 'Open', 'Read', 'Read')
  try {
    Invoke-Setup $Installer '/P /UPDATE /R /ARGS' 32
    Assert-Equal (Read-PreviewValue $arp 'DisplayVersion') '1.0.1' 'Locked app version'
    Assert-Equal (Get-Content -LiteralPath $exe) 'old test payload' 'Locked app intact'
  } finally { $locked.Dispose() }
  $locked = [IO.File]::Open($uninstall, 'Open', 'Read', 'Read')
  try {
    Invoke-Setup $Installer '/P /UPDATE /R /ARGS' 32
    Assert-Equal (Get-Content -LiteralPath $exe) 'old test payload' 'Locked uninstaller preserves app'
    Assert-Equal (Read-PreviewValue $arp 'DisplayVersion') '1.0.1' 'Locked uninstaller preserves version'
  } finally { $locked.Dispose() }
  Invoke-Setup $Installer '/P /UPDATE /R /ARGS'
  Assert-Identity
  Assert-Equal (Read-PreviewValue $run 'Veil') $startup 'Preserved sign-in registration'
  Invoke-Setup $uninstall "/S _?=$directory"
  foreach ($key in $arp,$scheme,$markdown,$application) {
    Assert-Equal ($registry.OpenSubKey("$root\$key")) $null "Removed $key"
  }
  Assert-Equal (Read-PreviewValue $location '') $null 'Removed install path'
  Assert-Equal (Read-PreviewValue $run 'Veil') $null 'Removed startup'
  Assert-Equal (Read-PreviewValue $openWith 'dev.veil.desktop.Markdown') $null 'Removed Markdown'
  Assert-Equal (Read-PreviewValue 'Classes\.md' '') 'OtherEditor' 'Preserved editor'
  Assert-Equal (Read-PreviewValue $openWith 'OtherEditor') '' 'Preserved other handlers'
  Assert-Equal (Test-Path -LiteralPath $exe) $false 'Removed app'
  Assert-Equal (Test-Path -LiteralPath $shortcut) $false 'Removed shortcut'
  Assert-Equal (Get-Content -LiteralPath $sentinel) 'keep' 'Preserved unrelated file'
  # A later owner may have replaced our handlers. Never delete its commands.
  Invoke-Setup $Installer '/S'
  $directory = Join-Path $base 'Veil'
  $uninstall = Join-Path $directory 'uninstall.exe'
  foreach ($key in $scheme,$markdown,$application) {
    Write-PreviewValue "$key\shell\open\command" '' 'foreign-command'
  }
  Write-PreviewValue $run 'Veil' 'foreign-startup'
  Invoke-Setup $uninstall "/S _?=$directory"
  foreach ($key in $scheme,$markdown,$application) {
    Assert-Equal (Read-PreviewValue "$key\shell\open\command" '') 'foreign-command' 'Changed handler'
  }
  Assert-Equal (Read-PreviewValue $run 'Veil') 'foreign-startup' 'Changed startup'
  Write-Host 'Fresh install, locked file, passive replacement, custom path and uninstall passed.'
} finally {
  $registry.DeleteSubKeyTree($root, $false)
  # Only test-created paths under this fresh GUID. Never recurse into an install directory.
  foreach ($directory in (Join-Path $base 'Veil'),(Join-Path $base 'Custom Veil')) {
    foreach ($filename in 'veil-desktop.exe','uninstall.exe','Veil.lnk','keep-me.txt') {
      $file = Join-Path $directory $filename
      if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
  }
  foreach ($folder in (Join-Path $base 'Veil'),(Join-Path $base 'Custom Veil'),$base) {
    if ((Test-Path -LiteralPath $folder) -and !(Get-ChildItem -LiteralPath $folder -Force)) {
      Remove-Item -LiteralPath $folder
    }
  }
}
