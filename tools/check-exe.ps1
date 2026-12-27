# Verify the built exe before packaging: version info and exactly one
# manifest that requires administrator rights. Used by build.ps1 and the release workflow.
# (Messages are ASCII so Windows PowerShell 5.1 reads this file correctly.)
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'

$item = Get-Item $Exe
$info = $item.VersionInfo
"{0}  {1:N1} MB" -f $item.Name, ($item.Length / 1MB)
"  ProductName     $($info.ProductName)"
"  FileDescription $($info.FileDescription)"
"  CompanyName     $($info.CompanyName)"
"  ProductVersion  $($info.ProductVersion)"
$bytes = [IO.File]::ReadAllBytes($item.FullName)
$sha = [Security.Cryptography.SHA256]::Create().ComputeHash($bytes)
"  SHA-256         $([BitConverter]::ToString($sha) -replace '-')"
if ($info.ProductName -ne 'RedeemHelper' -or $info.ProductVersion -ne $Version) { throw 'version info is missing or wrong' }

$text = [Text.Encoding]::ASCII.GetString($bytes)
$levels = @([regex]::Matches($text, 'requestedExecutionLevel\s+level="(\w+)"') | ForEach-Object { $_.Groups[1].Value })
if ($levels.Count -ne 1 -or $levels[0] -ne 'requireAdministrator') { throw "unexpected manifest: $levels" }
"  Manifest        $($levels[0])"
