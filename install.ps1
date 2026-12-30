#Requires -RunAsAdministrator
# Copies Kolibri to Program Files and starts it with admin rights at sign-in.
# Program Files, because a task with admin rights must not start a file anyone can replace.
param([string]$Exe = "$PSScriptRoot\kolibri.exe")
$ErrorActionPreference = 'Stop'
$dir = "$env:ProgramFiles\Kolibri"
Get-Process kolibri -ErrorAction Ignore | Where-Object Path -eq "$dir\kolibri.exe" | Stop-Process -Force
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item -LiteralPath $Exe "$dir\kolibri.exe" -Force
# Windows Search only finds apps that have a Start menu shortcut.
$link = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Programs'))\Kolibri.lnk")
$link.TargetPath = "$dir\kolibri.exe"
$link.Save()
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$task = @{
    TaskName  = 'Kolibri'
    Action    = New-ScheduledTaskAction -Execute "$dir\kolibri.exe" -Argument '--tray'
    Trigger   = New-ScheduledTaskTrigger -AtLogOn -User $user
    Principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
    # The defaults would block the start on battery and end the app after 3 days.
    Settings  = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0
}
Register-ScheduledTask @task -Force | Out-Null
Start-ScheduledTask -TaskName Kolibri
