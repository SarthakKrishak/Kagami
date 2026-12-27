# Draws assets\app.ico: a K made of a phone and an arm with its reflection. website\icon.svg is the same mark.
Add-Type -AssemblyName System.Drawing
$out = Join-Path $PSScriptRoot '..\assets\app.ico'
function Get-Colour([string]$hex) { [Drawing.ColorTranslator]::FromHtml($hex) }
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
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'; $g.ScaleTransform($n / 100.0, $n / 100.0)
    $tile = New-Object Drawing.Drawing2D.LinearGradientBrush ((New-Object Drawing.PointF 0, -1), (New-Object Drawing.PointF 0, 101), (Get-Colour '#ff5c38'), (Get-Colour '#f03c1a'))
    $g.FillPath($tile, (New-Rounded 0 0 100 100 23))
    # Small sizes sit on whole pixels and get a paler reflection, so the K stays sharp.
    $small = $n -le 24
    $x, $w = if ($small) { 18.75, 25 } else { 19, 26 }
    $g.FillPath([Drawing.Brushes]::White, (New-Rounded $x 17 $w 66 7))
    foreach ($half in @(@('#ffffff', 46.2, 19), @($(if ($small) { '#ffcabd' } else { '#ffb9a8' }), 53.8, 81))) {
        $colour, $near, $far = $half
        $points = [Drawing.PointF[]]@((New-Object Drawing.PointF 51.5, $near), (New-Object Drawing.PointF 66.2, $far), (New-Object Drawing.PointF 82.5, $far), (New-Object Drawing.PointF 67.8, $near))
        $pen = New-Object Drawing.Pen (Get-Colour $colour), 4; $pen.LineJoin = 'Round'
        $g.FillPolygon((New-Object Drawing.SolidBrush (Get-Colour $colour)), $points); $g.DrawPolygon($pen, $points)
    }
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
