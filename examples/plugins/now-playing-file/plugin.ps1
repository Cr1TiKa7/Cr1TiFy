# Now Playing File, a plugin for Cr1TiFy.
# The window sends one JSON object per line on stdin; this script answers on stdout.
# See the top of src/plugins.rs (or the "Plugins" part of the README) for the protocol.

$file = Join-Path $PSScriptRoot 'now-playing.txt'
$utf8 = New-Object System.Text.UTF8Encoding($false)
[Console]::InputEncoding = $utf8
[Console]::OutputEncoding = $utf8

function Write-Say($object) {
    [Console]::Out.WriteLine(($object | ConvertTo-Json -Compress))
    [Console]::Out.Flush()
}

while ($true) {
    $line = [Console]::In.ReadLine()
    if ($null -eq $line) { break }                 # the window closed the pipe
    $event = $line | ConvertFrom-Json

    if ($event.type -eq 'quit') {
        break
    } elseif ($event.type -eq 'track') {
        $text = ''
        if ($event.name) { $text = ($event.artists -join ', ') + ' - ' + $event.name }
        [System.IO.File]::WriteAllText($file, $text, $utf8)
    } elseif ($event.type -eq 'command' -and $event.id -eq 'clear') {
        [System.IO.File]::WriteAllText($file, '', $utf8)
        Write-Say @{ type = 'toast'; text = 'now-playing.txt cleared' }
    }
}
