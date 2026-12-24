# Starts a program, lets it settle, and prints its private working set and idle CPU use.
#   powershell -File scripts\measure-idle.ps1 target\release\gitnewton.exe [arguments]
param(
    [Parameter(Mandatory)] [string] $Program,
    [string[]] $Arguments = @(),
    [int] $SettleSeconds = 12,
    [int] $SampleSeconds = 10
)
$start = @{ FilePath = (Resolve-Path $Program).Path; PassThru = $true }
if ($Arguments.Count) { $start.ArgumentList = $Arguments }
$process = Start-Process @start
try {
    Start-Sleep -Seconds $SettleSeconds
    $process.Refresh()
    if ($process.HasExited) { throw "The program ended early with code $($process.ExitCode)" }
    $before = $process.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds $SampleSeconds
    $process.Refresh()
    $cpu = $process.TotalProcessorTime.TotalMilliseconds - $before
    $row = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$($process.Id)"
    [pscustomobject]@{
        Program             = Split-Path $Program -Leaf
        PrivateWorkingSetMB = [math]::Round($row.WorkingSetPrivate / 1MB, 1)
        CommittedMB         = [math]::Round($process.PrivateMemorySize64 / 1MB, 1)
        IdleCpuMs           = [math]::Round($cpu, 1)
        OverSeconds         = $SampleSeconds
    } | Format-List
} finally {
    if (-not $process.HasExited) { Stop-Process -Id $process.Id }
}
