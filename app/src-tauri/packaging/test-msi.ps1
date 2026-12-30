# Installs, repairs, upgrades and removes the MSI on a throw-away CI runner.
# $SameVersionMsi is another build of $Version: same version, new ProductCode, other files.
# Never run this on a real computer.
param(
    [Parameter(Mandatory)] [string] $Msi,
    [Parameter(Mandatory)] [string] $UpgradeMsi,
    [Parameter(Mandatory)] [string] $SameVersionMsi,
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
$SameVersionMsi = (Resolve-Path $SameVersionMsi).Path
$files = 'evren-ajan-app.exe', 'evren-ajan.exe', 'LICENSE.txt', 'NOTICE.txt', 'THIRD-PARTY-LICENSES.txt'
$productKey = "HKLM:\Software\Evren Ajan gayriresmi projesi\$name"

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
foreach ($file in $files) {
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
& (Join-Path $folder 'evren-ajan.exe') --version | Write-Host
Assert ($LASTEXITCODE -eq 0) 'the installed CLI still runs after the refused downgrade'
$app = Start-Process -FilePath (Join-Path $folder 'evren-ajan-app.exe') -PassThru
Start-Sleep -Seconds 10
Assert (-not $app.HasExited) 'the installed app still runs after the refused downgrade'
Stop-Process -Id $app.Id -Force
$app.WaitForExit()

Assert ((Invoke-Msi @('/x', "`"$UpgradeMsi`"")) -eq 0) 'silent uninstall'
Assert (-not (Test-Path -LiteralPath $folder)) 'program folder is gone'
Assert (-not (Test-Path -LiteralPath $startMenu)) 'Start menu shortcut is gone'
Assert (-not (Test-Path -LiteralPath $desktop)) 'desktop shortcut is gone'
Assert (-not (Get-Installed)) 'no installed entry left'
Assert-Policy 'uninstall'

# Two builds of one version, as trial users get them.
function Get-ProductCode([string] $Path) {
    Get-MsiRows $Path "SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductCode'" 1
}
# The files a package carries, unpacked without installing it.
function Get-PackageHashes([string] $Path, [string] $Label) {
    $image = Join-Path $env:RUNNER_TEMP "image-$Label"
    Assert ((Invoke-Msi @('/a', "`"$Path`"", "TARGETDIR=`"$image`"")) -eq 0) "unpack $Label"
    $hashes = @{}
    foreach ($file in $files) {
        $found = @(Get-ChildItem -LiteralPath $image -Recurse -File -Filter $file)
        Assert ($found.Count -eq 1) "$Label carries one $file"
        $hashes[$file] = (Get-FileHash -LiteralPath $found[0].FullName).Hash
    }
    return $hashes
}
function Get-Different($Hashes) {
    @($files | Where-Object {
        $path = Join-Path $folder $_
        -not (Test-Path -LiteralPath $path) -or (Get-FileHash -LiteralPath $path).Hash -ne $Hashes[$_]
    })
}
function Assert-OneInstall($Hashes, $Code, $Label) {
    $different = Get-Different $Hashes
    Assert ($different.Count -eq 0) "every installed file is from $Label (different: $($different -join ', '))"
    $entries = @(Get-Installed)
    Assert ($entries.Count -eq 1) "one entry in the installed programs list (found $($entries.Count))"
    Assert ($entries[0].PSChildName -eq $Code -and $entries[0].DisplayVersion -eq $Version) "the entry is $Label, version $Version"
    $links = @(Get-ChildItem -LiteralPath "$env:PUBLIC\Desktop", "$env:USERPROFILE\Desktop",
            "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu", $folder `
            -Recurse -File -Filter '*.lnk' -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like 'Evren*' } | ForEach-Object FullName | Sort-Object)
    $links | Write-Host
    $uninstall = Join-Path $folder "$name kald$([char]0x131)r.lnk"
    $expected = @($desktop, $startMenu, $uninstall | Sort-Object)
    Assert (($links -join ';') -eq ($expected -join ';')) 'each shortcut exists once: desktop, Start menu, uninstall in the program folder'
    # WScript.Shell cannot open a path with a letter outside the ANSI code page.
    $copy = Join-Path $env:RUNNER_TEMP 'uninstall.lnk'
    Copy-Item -LiteralPath $uninstall -Destination $copy -Force
    $arguments = (New-Object -ComObject WScript.Shell).CreateShortcut($copy).Arguments
    Assert ($arguments -eq "/x $Code") "the uninstall shortcut removes $Label ($arguments)"
}
function Assert-Removed($Label) {
    Assert (-not (Test-Path -LiteralPath $folder)) "$Label`: program folder is gone"
    Assert (-not (Test-Path -LiteralPath $startMenu)) "$Label`: Start menu shortcut is gone"
    Assert (-not (Test-Path -LiteralPath (Split-Path $startMenu))) "$Label`: Start menu folder is gone"
    Assert (-not (Test-Path -LiteralPath $desktop)) "$Label`: desktop shortcut is gone"
    Assert (-not (Get-Installed)) "$Label`: no installed entry left"
    Assert (-not (Test-Path -LiteralPath $productKey)) "$Label`: no registry key left"
    Assert-Policy $Label
}

$codeA = Get-ProductCode $Msi
$codeB = Get-ProductCode $SameVersionMsi
Assert ($codeA -ne $codeB) "builds A and B have different ProductCodes ($codeA, $codeB)"
$hashA = Get-PackageHashes $Msi 'A'
$hashB = Get-PackageHashes $SameVersionMsi 'B'
foreach ($file in 'evren-ajan-app.exe', 'evren-ajan.exe', 'NOTICE.txt') {
    Assert ($hashA[$file] -ne $hashB[$file]) "A and B differ in $file"
}

Assert ((Invoke-Msi @('/i', "`"$Msi`"")) -eq 0) 'install build A'
Assert-OneInstall $hashA $codeA 'A'
Assert ((Invoke-Msi @('/i', "`"$SameVersionMsi`"")) -eq 0) 'install build B of the same version over A'
Assert-OneInstall $hashB $codeB 'B'
Assert-Policy 'same version install'
& (Join-Path $folder 'evren-ajan.exe') --version | Write-Host
Assert ($LASTEXITCODE -eq 0) "build B's CLI runs"

# With one version number Windows cannot tell which build is older.
Assert ((Invoke-Msi @('/i', "`"$Msi`"")) -eq 0) 'install build A again over B'
Assert-OneInstall $hashA $codeA 'A'
Assert ((Invoke-Msi @('/x', $codeA)) -eq 0) 'uninstall after the same version installs'
Assert-Removed 'same version uninstall'

# The app is open while the other build is installed silently.
Assert ((Invoke-Msi @('/i', "`"$Msi`"")) -eq 0) 'install build A with no app running'
$app = Start-Process -FilePath (Join-Path $folder 'evren-ajan-app.exe') -PassThru
Start-Sleep -Seconds 20
$app.Refresh()
Assert (-not $app.HasExited) 'build A is running'
Write-Host "running app: session $($app.SessionId), window '$($app.MainWindowTitle)'; this script: session $((Get-Process -Id $PID).SessionId)"
$log = Join-Path $env:RUNNER_TEMP 'msi-running.log'
$code = (Start-Process msiexec.exe -ArgumentList @('/i', "`"$SameVersionMsi`"", '/qn', '/norestart', '/l*v', "`"$log`"") -Wait -PassThru).ExitCode
$app.Refresh()
Write-Host "RECORD app running: exit code $code, old app process ended: $($app.HasExited)"
Select-String -Path $log -Pattern 'RESTART MANAGER|in use|reboot|restart|1603|3010' | Select-Object -First 40 -ExpandProperty Line | Write-Host
$different = Get-Different $hashB
Write-Host "RECORD files not yet from B: $(if ($different) { $different -join ', ' } else { 'none' })"
Assert ($code -in 0, 3010) "installing over the running app succeeds (exit code $code)"
Assert (@(Get-Installed).Count -eq 1 -and (Get-Installed).PSChildName -eq $codeB) 'one entry, build B'
if ($code -eq 0) { Assert ($different.Count -eq 0) 'exit code 0: every installed file is from B already' }
if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
if ($code -eq 0) {
    Assert-OneInstall $hashB $codeB 'B'
    Assert ((Invoke-Msi @('/x', $codeB)) -eq 0) 'uninstall after installing over the running app'
    Assert-Removed 'running app uninstall'
}
Assert-Policy 'install over the running app'
