# Code size check (AGENTS.md, "Code size"): files over 500 non-blank lines and functions over 80 lines in crates/ and
# tools/. Run from the repo root: powershell -File tools\style\check.ps1 [paths...]
# With paths, only those .rs files (or folders) are checked; the function list still covers crates/ and tools/.
param([string[]]$Paths)

$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Push-Location $root
try {
    $targets = if ($Paths) { $Paths } else { @('crates', 'tools') }
    $files = Get-ChildItem -Recurse -Include *.rs -Path $targets |
        Where-Object { $_.FullName -notmatch '\\target\\' }
    $over = $files | ForEach-Object {
        $n = (Get-Content $_.FullName | Where-Object { $_.Trim() }).Count
        if ($n -gt 500) { [pscustomobject]@{ Lines = $n; File = $_.FullName.Replace("$root\", '') } }
    }
    if ($over) {
        "Files over 500 non-blank lines:"
        $over | Sort-Object Lines -Descending | Format-Table -AutoSize | Out-String
    } else {
        "OK: no file over 500 non-blank lines ($($files.Count) checked)"
    }
    # Code functions over 80 lines; test functions are listed too and may go to 120.
    python -I tools\style\fnlen.py 80 | Where-Object { $_ -notmatch ' test ' -or [int]($_.Trim().Split(' ')[0]) -gt 120 }
    if ($over) { exit 1 }
} finally {
    Pop-Location
}
