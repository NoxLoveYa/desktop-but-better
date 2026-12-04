<#
  Acceptance check A5 helper: average 3D-engine GPU utilisation of dwm.exe and of a process
  (default live-backdrop.exe) over N seconds, from the "GPU Engine" performance counters.

  Run it next to a running spike, once per state, and once more with the spike closed:

    .\scripts\gpu-usage.ps1 -Seconds 30            # the spike is running (idle, video, or drag)
    .\scripts\gpu-usage.ps1 -Seconds 30 -Process none   # baseline: dwm.exe only

  Utilisation is a percentage of one engine, summed over the process's 3D engine instances.
#>
param(
    [int]$Seconds = 30,
    [string]$Process = 'live-backdrop'
)

$names = @('dwm')
if ($Process -ne 'none') { $names += $Process }
$pids = @{}
foreach ($n in $names) {
    $p = Get-Process -Name $n -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($p) { $pids[$n] = $p.Id } else { Write-Host "$n is not running" }
}
if ($pids.Count -eq 0) { exit 1 }

$samples = Get-Counter -Counter '\GPU Engine(*engtype_3D)\Utilization Percentage' `
    -SampleInterval 1 -MaxSamples $Seconds
$sum = @{}
foreach ($n in $pids.Keys) { $sum[$n] = 0.0 }
foreach ($s in $samples) {
    foreach ($n in $pids.Keys) {
        $id = $pids[$n]
        $sum[$n] += ($s.CounterSamples |
            Where-Object { $_.InstanceName -like "pid_${id}_*" } |
            Measure-Object -Property CookedValue -Sum).Sum
    }
}
foreach ($n in $pids.Keys) {
    '{0,-16} pid {1,-7} 3D engine, average over {2} s: {3:N2} %' -f $n, $pids[$n], $Seconds, ($sum[$n] / $Seconds)
}
