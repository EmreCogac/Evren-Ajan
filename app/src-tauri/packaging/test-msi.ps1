# Installs, repairs, upgrades and removes the MSI on a throw-away CI runner.
# Never run this on a real computer.
param(
    [Parameter(Mandatory)] [string] $Msi,
    [Parameter(Mandatory)] [string] $UpgradeMsi,
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $UpgradeVersion
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'CI only.' }

$name = 'Evren Ajan (gayriresmi)'
$folder = Join-Path $env:ProgramFiles $name
$startMenu = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\$name\$name.lnk"
$desktop = Join-Path $env:PUBLIC "Desktop\$name.lnk"
$policyFolder = Join-Path $env:ProgramData 'evren-ajan'
$policy = Join-Path $policyFolder 'policy.toml'
$Msi = (Resolve-Path $Msi).Path
$UpgradeMsi = (Resolve-Path $UpgradeMsi).Path

function Assert($condition, $message) {
    if (-not $condition) { throw "FAILED: $message" }
    Write-Host "ok: $message"
}
function Invoke-Msi([string[]] $Arguments) {
    $log = Join-Path $env:RUNNER_TEMP "msi-$([guid]::NewGuid()).log"
    $all = $Arguments + @('/qn', '/norestart', '/l*v', "`"$log`"")
    $code = (Start-Process msiexec.exe -ArgumentList $all -Wait -PassThru).ExitCode
    Write-Host "msiexec $($Arguments -join ' ') -> $code"
    if ($code -ne 0) { Get-Content $log -Tail 40 | Write-Host }
    return $code
}
function Get-Installed {
    Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' |
        Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq $name }
}
function Get-MsiRows([string] $Path, [string] $Query, [int] $Columns) {
    $call = { param($object, $method, $kind, $values) $object.GetType().InvokeMember($method, $kind, $null, $object, $values) }
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $database = & $call $installer 'OpenDatabase' 'InvokeMethod' @($Path, 0)
    $view = & $call $database 'OpenView' 'InvokeMethod' @($Query)
    & $call $view 'Execute' 'InvokeMethod' $null | Out-Null
    while ($record = & $call $view 'Fetch' 'InvokeMethod' $null) {
        $row = for ($i = 1; $i -le $Columns; $i++) { & $call $record 'StringData' 'GetProperty' @($i) }
        $row -join ' | '
    }
}

# What the package is able to do, before it is run.
$language = Get-MsiRows $Msi "SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductLanguage'" 1
Assert ($language -eq '1055') 'the MSI is Turkish (1055)'
$actions = @(Get-MsiRows $Msi 'SELECT `Action`, `Type`, `Source`, `Target` FROM `CustomAction`' 4)
$actions | Write-Host
Assert (-not ($actions -match 'http|powershell|WebView|cmd\.exe|curl|bitsadmin')) 'no custom action downloads or runs a shell'
$directories = @(Get-MsiRows $Msi 'SELECT `Directory`, `DefaultDir` FROM `Directory`' 2)
Assert (-not ($directories -match 'CommonAppData|evren-ajan')) 'the MSI does not own the policy folder'

Assert (-not (Test-Path $policyFolder)) 'clean runner: no policy folder'
Assert ((Invoke-Msi @('/i', "`"$Msi`"")) -eq 0) 'silent install'
foreach ($file in 'evren-ajan-app.exe', 'evren-ajan.exe', 'LICENSE.txt', 'NOTICE.txt', 'THIRD-PARTY-LICENSES.txt') {
    Assert (Test-Path -LiteralPath (Join-Path $folder $file)) "installed: $file"
}
Get-ChildItem -LiteralPath $folder | Select-Object Name, Length | Format-Table | Out-String | Write-Host
Assert (Test-Path -LiteralPath $startMenu) 'Start menu shortcut'
Assert ((Get-Installed).DisplayVersion -eq $Version) "listed as installed, version $Version"
Assert (-not (Test-Path $policyFolder)) 'the installer did not create the policy folder'

foreach ($exe in 'evren-ajan-app.exe', 'evren-ajan.exe') {
    $bytes = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Join-Path $folder $exe)))
    Assert (-not ($bytes -match '(?i)vcruntime140')) "$exe needs no Visual C++ redistributable"
}
$output = & (Join-Path $folder 'evren-ajan.exe') --version
Assert ($LASTEXITCODE -eq 0 -and $output -eq "evren-ajan $Version") "CLI --version prints '$output'"

$app = Start-Process -FilePath (Join-Path $folder 'evren-ajan-app.exe') -PassThru
Start-Sleep -Seconds 20
$app.Refresh()
Assert (-not $app.HasExited) 'the app keeps running'
Write-Host "window title: $($app.MainWindowTitle)"
Stop-Process -Id $app.Id -Force
$app.WaitForExit()

New-Item -ItemType Directory -Path $policyFolder | Out-Null
Set-Content -Path $policy -Value 'locked = true' -Encoding ascii
$hash = (Get-FileHash $policy).Hash
function Assert-Policy($when) {
    Assert ((Test-Path $policy) -and (Get-FileHash $policy).Hash -eq $hash) "policy.toml unchanged after $when"
}

Assert ((Invoke-Msi @('/fa', "`"$Msi`"")) -eq 0) 'repair'
Assert-Policy 'repair'

Assert ((Invoke-Msi @('/i', "`"$UpgradeMsi`"")) -eq 0) "upgrade to $UpgradeVersion"
Assert (@(Get-Installed).Count -eq 1 -and (Get-Installed).DisplayVersion -eq $UpgradeVersion) 'one entry, new version'
Assert-Policy 'upgrade'

Assert ((Invoke-Msi @('/i', "`"$Msi`"")) -ne 0) 'downgrade is refused'
Assert ((Get-Installed).DisplayVersion -eq $UpgradeVersion) 'still the new version'

Assert ((Invoke-Msi @('/x', "`"$UpgradeMsi`"")) -eq 0) 'silent uninstall'
Assert (-not (Test-Path -LiteralPath $folder)) 'program folder is gone'
Assert (-not (Test-Path -LiteralPath $startMenu)) 'Start menu shortcut is gone'
Assert (-not (Test-Path -LiteralPath $desktop)) 'desktop shortcut is gone'
Assert (-not (Get-Installed)) 'no installed entry left'
Assert-Policy 'uninstall'
