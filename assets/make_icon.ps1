param([string]$Out = "$PSScriptRoot")
Add-Type -AssemblyName System.Drawing
$ErrorActionPreference = 'Stop'

function Draw([int]$S) {
    $bmp = New-Object Drawing.Bitmap $S, $S
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([Drawing.Color]::Transparent)
    $k = $S / 256.0

    $cx = 112 * $k; $cy = 120 * $k; $rOut = 100 * $k; $rIn = 80 * $k; $n = 10
    $pts = New-Object System.Collections.Generic.List[Drawing.PointF]
    for ($i = 0; $i -lt $n; $i++) {
        $a = 2 * [Math]::PI * $i / $n
        $step = 2 * [Math]::PI / $n
        foreach ($p in @(@(-0.50, $rIn), @(-0.28, $rOut), @(0.28, $rOut), @(0.50, $rIn))) {
            $ang = $a + $p[0] * $step * 0.5
            $pts.Add((New-Object Drawing.PointF ($cx + $p[1] * [Math]::Cos($ang)), ($cy + $p[1] * [Math]::Sin($ang))))
        }
    }
    $gear = New-Object Drawing.Drawing2D.GraphicsPath
    $gear.AddPolygon($pts.ToArray())
    $hole = 30 * $k
    $gear.AddEllipse($cx - $hole, $cy - $hole, 2 * $hole, 2 * $hole)
    $steel = New-Object Drawing.Drawing2D.LinearGradientBrush (New-Object Drawing.PointF 0, 0), (New-Object Drawing.PointF $S, $S), ([Drawing.Color]::FromArgb(255, 176, 186, 198)), ([Drawing.Color]::FromArgb(255, 92, 102, 116))
    $g.FillPath($steel, $gear)
    $g.DrawPath((New-Object Drawing.Pen ([Drawing.Color]::FromArgb(255, 60, 68, 80)), ([single](4 * $k))), $gear)

    $leaf = New-Object Drawing.Drawing2D.GraphicsPath
    $b = New-Object Drawing.PointF (96 * $k), (228 * $k)
    $t = New-Object Drawing.PointF (244 * $k), (64 * $k)
    $leaf.AddBezier($b, (New-Object Drawing.PointF (70 * $k), (120 * $k)), (New-Object Drawing.PointF (150 * $k), (50 * $k)), $t)
    $leaf.AddBezier($t, (New-Object Drawing.PointF (236 * $k), (150 * $k)), (New-Object Drawing.PointF (180 * $k), (220 * $k)), $b)
    $leaf.CloseFigure()
    $green = New-Object Drawing.Drawing2D.LinearGradientBrush $b, $t, ([Drawing.Color]::FromArgb(255, 30, 140, 70)), ([Drawing.Color]::FromArgb(255, 110, 220, 120))
    $g.FillPath($green, $leaf)
    $g.DrawPath((New-Object Drawing.Pen ([Drawing.Color]::FromArgb(255, 18, 90, 45)), ([single](4 * $k))), $leaf)
    if ($S -ge 32) {
        $vein = New-Object Drawing.Pen ([Drawing.Color]::FromArgb(230, 225, 255, 225)), ([single](5 * $k))
        $vein.StartCap = 'Round'; $vein.EndCap = 'Round'
        $g.DrawBezier($vein, (New-Object Drawing.PointF (84 * $k), (244 * $k)), (New-Object Drawing.PointF (130 * $k), (180 * $k)), (New-Object Drawing.PointF (170 * $k), (130 * $k)), (New-Object Drawing.PointF (226 * $k), (84 * $k)))
    }
    $g.Dispose()
    return $bmp
}

$sizes = 256, 64, 48, 32, 16
$pngs = foreach ($s in $sizes) {
    $bmp = Draw $s
    $ms = New-Object IO.MemoryStream
    $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png)
    if ($s -eq 256) { $bmp.Save("$Out\icon.png", [Drawing.Imaging.ImageFormat]::Png) }
    $bmp.Dispose()
    , $ms.ToArray()
}

$fs = [IO.File]::Create("$Out\icon.ico")
$w = New-Object IO.BinaryWriter $fs
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]; $dim = if ($s -ge 256) { 0 } else { $s }
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$pngs[$i].Length); $w.Write([uint32]$offset)
    $offset += $pngs[$i].Length
}
foreach ($p in $pngs) { $w.Write($p) }
$w.Close()
"icon.png + icon.ico générés dans $Out"
