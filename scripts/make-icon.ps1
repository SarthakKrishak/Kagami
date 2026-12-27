# Draws assets\app.ico: a phone with a cursor on a blue tile.
Add-Type -AssemblyName System.Drawing
$out = Join-Path $PSScriptRoot '..\assets\app.ico'
function New-Rounded([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = New-Object Drawing.Drawing2D.GraphicsPath
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure(); $p
}
$images = foreach ($n in 16, 24, 32, 48, 64, 256) {
    $b = New-Object Drawing.Bitmap $n, $n
    $g = [Drawing.Graphics]::FromImage($b)
    $g.SmoothingMode = 'AntiAlias'; $g.ScaleTransform($n / 64.0, $n / 64.0)
    $blue = New-Object Drawing.Drawing2D.LinearGradientBrush ((New-Object Drawing.PointF 0, 0), (New-Object Drawing.PointF 0, 64), [Drawing.Color]::FromArgb(92, 146, 255), [Drawing.Color]::FromArgb(38, 88, 220))
    $g.FillPath($blue, (New-Rounded 2 2 60 60 14))
    $g.FillPath([Drawing.Brushes]::Black, (New-Rounded 19 8 26 48 6))
    $g.FillPath((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(236, 242, 255))), (New-Rounded 21.5 10.5 21 43 4))
    $cursor = [Drawing.PointF[]]@('31,25', '31,46', '35.6,41.6', '38.8,48.6', '42,47.1', '38.9,40.3', '45.2,39.9' | ForEach-Object { $c = $_ -split ','; New-Object Drawing.PointF ([float]$c[0]), ([float]$c[1]) })
    $g.FillPolygon((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(38, 88, 220))), $cursor)
    $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $b.Dispose()
    , @($n, $m.ToArray())
}
$f = New-Object IO.BinaryWriter ([IO.File]::Create($out))
$f.Write([uint16]0); $f.Write([uint16]1); $f.Write([uint16]$images.Count)
$at = 6 + 16 * $images.Count
foreach ($i in $images) {
    $s = [byte]($i[0] % 256)
    $f.Write($s); $f.Write($s); $f.Write([uint16]0); $f.Write([uint16]1); $f.Write([uint16]32)
    $f.Write([uint32]$i[1].Length); $f.Write([uint32]$at); $at += $i[1].Length
}
foreach ($i in $images) { $f.Write([byte[]]$i[1]) }
$f.Close()
