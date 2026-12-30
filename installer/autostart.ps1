# Starts Kolibri with admin rights at sign-in. Run by the setup, which has already put it into Program Files:
# a task with admin rights must not start a file anyone can replace.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$task = @{
    TaskName  = 'Kolibri'
    Action    = New-ScheduledTaskAction -Execute $Exe -Argument '--tray'
    Trigger   = New-ScheduledTaskTrigger -AtLogOn -User $user
    Principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
    # The defaults would block the start on battery and end the app after 3 days.
    Settings  = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0
}
Register-ScheduledTask @task -Force | Out-Null
