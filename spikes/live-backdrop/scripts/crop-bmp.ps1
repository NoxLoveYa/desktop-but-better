param([string]$In, [string]$Out, [int]$X = 0, [int]$W = 600, [int]$Zoom = 2)
Add-Type -AssemblyName System.Drawing
$b = [System.Drawing.Bitmap]::FromFile($In)
$h = $b.Height
$crop = New-Object System.Drawing.Bitmap $W, $h
$g = [System.Drawing.Graphics]::FromImage($crop)
$g.DrawImage($b, (New-Object System.Drawing.Rectangle 0, 0, $W, $h), (New-Object System.Drawing.Rectangle $X, 0, $W, $h), [System.Drawing.GraphicsUnit]::Pixel)
$big = New-Object System.Drawing.Bitmap ($W * $Zoom), ($h * $Zoom)
$g2 = [System.Drawing.Graphics]::FromImage($big)
$g2.InterpolationMode = 'NearestNeighbor'
$g2.PixelOffsetMode = 'Half'
$g2.DrawImage($crop, 0, 0, ($W * $Zoom), ($h * $Zoom))
$big.Save($Out)
$b.Dispose()
