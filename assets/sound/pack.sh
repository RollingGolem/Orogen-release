#!/usr/bin/env bash
# assets/sound/pack.sh: renders sounds.json and fall.json with earshot (https://github.com/Leonxlnx/earshot) to what engine/sound.rs plays: 16 bits, one channel, 48 kHz, no header.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
made=$(mktemp -d); trap 'rm -r "$made"' EXIT
earshot make --spec sounds.json -o "$made"
for f in "$made"/*.wav; do
    ffmpeg -v error -y -i "$f" -ac 1 -ar 48000 -f s16le "$(basename "$f" .wav).pcm"
done
# The great fall is built of others, and its end goes over into its beginning.
earshot make --recipe fall.json -o "$made/fall.wav"
ffmpeg -v error -y -i "$made/fall.wav" -filter_complex "asplit[a][b]; [a]atrim=2:14.5,asetpts=PTS-STARTPTS[a]; [b]atrim=0.5:2,asetpts=PTS-STARTPTS[b];
    [a][b]acrossfade=d=1.5:c1=qsin:c2=qsin,volume=-8dB" -ac 1 -ar 48000 -f s16le fall.pcm
