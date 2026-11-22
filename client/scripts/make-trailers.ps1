# Makes the synthetic trailers the fake daemon shows (ASOBIA_FAKE_TRAILERS) and the smoke test
# plays: short, silent, made only of FFmpeg's own generated patterns (no third-party footage).
# The results are committed in assets/trailers; run this again only to change them.
#
# Usage (from the client folder):
#   .\scripts\make-trailers.ps1 [-Out <folder>] [-FFmpeg <ffmpeg.exe>] [-Make clips,stream]
#
# `stream` makes stream\: a trailer cut the way Steam cuts its HLS trailers (fragmented MP4
# pieces, the video and a silent audio track separate, one init piece each), which the fake
# daemon hands out piece by piece as a download that grows (src/fake_daemon.rs).
#
# Needs an ffmpeg with libx264 (any recent build: the clips are H.264 High in MP4, yuv420p,
# the most common trailer format, which Qt's FFmpeg backend decodes in software and with
# D3D11VA). FFmpeg is looked up in -FFmpeg, $env:ASOBIA_FFMPEG, PATH, then the WinGet
# packages folder. Encoding is single-threaded with fixed settings, so the same ffmpeg build
# makes the same bytes.
param(
    [string]$Out = (Join-Path (Split-Path $PSScriptRoot -Parent) 'assets\trailers'),
    [string]$FFmpeg,
    [ValidateSet('clips', 'stream')][string[]]$Make = @('clips', 'stream')
)
$ErrorActionPreference = 'Stop'

function Find-FFmpeg {
    if ($FFmpeg) { return $FFmpeg }
    if ($env:ASOBIA_FFMPEG) { return $env:ASOBIA_FFMPEG }
    $inPath = Get-Command ffmpeg -ErrorAction SilentlyContinue
    if ($inPath) { return $inPath.Source }
    $winget = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Packages'
    $found = Get-ChildItem $winget -Recurse -Filter ffmpeg.exe -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found) { return $found.FullName }
    throw 'No ffmpeg found: pass -FFmpeg or set ASOBIA_FFMPEG'
}
$ff = Find-FFmpeg
New-Item -ItemType Directory -Force $Out | Out-Null

# 640 x 360 (Steam's smallest trailer size is 480p; cards show about 220 x 330 of it), 30 fps,
# 4 s. A closed GOP of 30 frames so a loop restarts at once, no audio track, faststart.
$common = @(
    '-hide_banner', '-loglevel', 'error', '-y',
    '-an', '-c:v', 'libx264', '-preset', 'slow', '-crf', '30', '-tune', 'animation',
    '-profile:v', 'high', '-pix_fmt', 'yuv420p', '-g', '30', '-threads', '1',
    '-x264-params', 'threads=1:sliced-threads=0',
    '-movflags', '+faststart', '-map_metadata', '-1', '-fflags', '+bitexact', '-flags:v', '+bitexact'
)
$size = '640x360'
$clips = [ordered]@{
    # Two slow colour fields with a drifting light bar: what a calm trailer looks like.
    'dusk.mp4'  = "gradients=s=${size}:r=30:d=4:c0=0x2f7f8f:c1=0xffd166:c2=0x6b4fa0:n=3:speed=0.02:seed=7," +
                  "drawbox=x='mod(t*160,800)-160':y=0:w=80:h=ih:color=white@0.25:t=fill"
    'ember.mp4' = "gradients=s=${size}:r=30:d=4:c0=0xc2563a:c1=0x1c1b22:c2=0xff8fab:n=3:speed=0.03:seed=11," +
                  "drawbox=x=0:y='mod(t*90,460)-100':w=iw:h=40:color=0xfff4e6@0.3:t=fill"
    # FFmpeg's test pattern: sharp edges and a running counter, to see playback and scaling.
    'pattern.mp4' = "testsrc2=s=${size}:r=30:d=4"
    # One flat, saturated colour over the whole frame: the smoke test's edge probe counts any
    # pixel of it outside the clip shape. A thin moving bar keeps the decoder busy.
    'probe.mp4' = "color=c=0xff00ff:s=${size}:r=30:d=3," +
                  "drawbox=x='mod(t*200,600)+20':y=150:w=20:h=60:color=0x00ff00:t=fill"
}
if ($Make -contains 'clips') {
    foreach ($name in $clips.Keys) {
        $target = Join-Path $Out $name
        & $ff -f lavfi -i $clips[$name] @common $target
        if ($LASTEXITCODE -ne 0) { throw "ffmpeg failed on $name" }
        '{0,-12} {1,7} bytes' -f $name, (Get-Item $target).Length
    }
}

if ($Make -contains 'stream') {
    # 8 s in 1 s pieces (a closed GOP of 30 frames each), like Steam's HLS trailers: H.264 video
    # and AAC audio (silence) in separate fragmented MP4 tracks. FFmpeg's own playlists stay
    # next to the pieces: the fake daemon reads the durations from them and writes its own.
    $stream = Join-Path $Out 'stream'
    New-Item -ItemType Directory -Force $stream | Out-Null
    $hls = @('-f', 'hls', '-hls_time', '1', '-hls_playlist_type', 'vod', '-hls_segment_type', 'fmp4',
        '-start_number', '1', '-hls_flags', 'independent_segments')
    $video = "gradients=s=${size}:r=30:d=8:c0=0x6b4fa0:c1=0x2f7f8f:c2=0xff8fab:n=3:speed=0.03:seed=5," +
             "drawbox=x='mod(t*120,760)-120':y=0:w=60:h=ih:color=white@0.3:t=fill"
    Push-Location $stream
    try {
        & $ff -hide_banner -loglevel error -y -f lavfi -i $video -an -c:v libx264 -preset slow -crf 32 `
            -tune animation -profile:v high -pix_fmt yuv420p -g 30 -keyint_min 30 -sc_threshold 0 `
            -threads 1 -x264-params 'threads=1:sliced-threads=0' -map_metadata -1 `
            -fflags +bitexact -flags:v +bitexact @hls -hls_fmp4_init_filename 'v-init.mp4' `
            -hls_segment_filename 'v-%05d.mp4' 'video.m3u8'
        if ($LASTEXITCODE -ne 0) { throw 'ffmpeg failed on the stream video' }
        & $ff -hide_banner -loglevel error -y -f lavfi -i 'anullsrc=r=48000:cl=stereo' -t 8 -vn `
            -c:a aac -b:a 32k -map_metadata -1 -fflags +bitexact -flags:a +bitexact @hls `
            -hls_fmp4_init_filename 'a-init.mp4' -hls_segment_filename 'a-%05d.mp4' 'audio.m3u8'
        if ($LASTEXITCODE -ne 0) { throw 'ffmpeg failed on the stream audio' }
    } finally {
        Pop-Location
    }
    $bytes = (Get-ChildItem $stream -File | Measure-Object Length -Sum).Sum
    '{0,-12} {1,7} bytes in {2} files' -f 'stream', $bytes, (Get-ChildItem $stream -File).Count
}
