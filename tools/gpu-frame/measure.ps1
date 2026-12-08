# GPU engine time per presented frame of the dock scene (docs/gpu-pass.md section 8).
# Starts the frame_cost test binary, samples its own process's 3D engine utilisation and the GPU clock while it
# presents, and prints microseconds of engine time per present. The test opens one NOACTIVATE window on the secondary
# monitor and takes no input.
#   cargo test -p dbb-shell --bin dbb-shell frame_cost --no-run     (prints the exe path)
#   powershell -File tools\gpu-frame\measure.ps1 -Exe <that exe> [-Seconds 10] [-Label before]
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [int]$Seconds = 10,
    [string]$Label = ''
)
$out = Join-Path $env:TEMP "dbb-frame-cost-$PID.txt"
$env:DBB_FRAME_SECS = [string]($Seconds + 6)
$p = Start-Process -FilePath $Exe -ArgumentList 'frame_cost', '--ignored', '--nocapture', '--test-threads=1' `
    -PassThru -NoNewWindow -RedirectStandardOutput $out -RedirectStandardError "$out.err"
if (-not $p) { throw 'could not start the test binary' }
$deadline = (Get-Date).AddSeconds(60)
while (-not ((Test-Path $out) -and (Select-String -Path $out -Pattern 'running' -Quiet)) -and (Get-Date) -lt $deadline) {
    if ($p.HasExited) { break }
    Start-Sleep -Milliseconds 100
}
if ($p.HasExited) { Get-Content $out, "$out.err"; throw 'the test ended before it ran' }
Start-Sleep -Seconds 3 # clocks and queues settle
$path = "\GPU Engine(pid_$($p.Id)_*)\Utilization Percentage"
$sum = 0.0; $n = 0; $clocks = @()
for ($i = 0; $i -lt $Seconds; $i++) {
    $s = (Get-Counter -Counter $path -SampleInterval 1 -MaxSamples 1).CounterSamples |
        Where-Object { $_.InstanceName -like '*engtype_3D*' } | Measure-Object CookedValue -Sum
    $sum += $s.Sum; $n++
    $clocks += [int](& nvidia-smi --query-gpu=clocks.gr '--format=csv,noheader,nounits' | Select-Object -First 1)
}
$p.WaitForExit(30000) | Out-Null
$text = Get-Content $out -Raw
$mean = $sum / [Math]::Max($n, 1)
$rate = if ($text -match '\(([\d.]+)/s\)') { [double]$Matches[1] } else { 280.0 }
$us = $mean / 100 * 1e6 / $rate
"{0}: 3D engine {1:N2} % over {2} s, {3:N1} presents/s, {4:N0} us of engine time per present, GPU clock {5}-{6} MHz" -f `
    $Label, $mean, $n, $rate, $us, ($clocks | Measure-Object -Minimum).Minimum, ($clocks | Measure-Object -Maximum).Maximum
($text -split "`n") | Where-Object { $_ -match 'FRAME-COST' }
