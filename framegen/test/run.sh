#!/usr/bin/env bash
# Doubles the frame rate of the reference recording and writes org_vs_gen.mp4:
# the original on the left, the generated video on the right.
set -euo pipefail

test_dir=$(cd "$(dirname "$0")" && pwd)
crate=$(dirname "$test_dir")
input=$test_dir/original.mp4
[[ -f $input ]] || { echo "missing $input" >&2; exit 1; }

cargo build --release --quiet --manifest-path "$crate/Cargo.toml"
generator=$crate/target/release/lume-framegen

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/in" "$work/left" "$work/right"

ffmpeg -v error -i "$input" -fps_mode passthrough "$work/in/%05d.png"
count=$(find "$work/in" -name '*.png' | wc -l)
rate=$(ffprobe -v error -select_streams v -show_entries stream=avg_frame_rate -of csv=p=0 "$input")
doubled=$(awk -F/ '{ printf "%.3f", 2 * $1 / $2 }' <<<"$rate")

frame() { printf '%05d.png' "$1"; }

for ((i = 1; i <= count; i++)); do
    real=$work/in/$(frame "$i")
    ln -s "$real" "$work/left/$(frame $((2 * i - 1)))"
    ln -s "$real" "$work/right/$(frame $((2 * i - 1)))"
    ((i < count)) || break
    ln -s "$real" "$work/left/$(frame $((2 * i)))"
    # The generator writes RGBA; ffmpeg stops when a sequence changes format.
    "$generator" "$real" "$work/in/$(frame $((i + 1)))" "$work/mid.png" >>"$work/log"
    ffmpeg -v error -i "$work/mid.png" -pix_fmt rgb24 "$work/right/$(frame $((2 * i)))"
done

ffmpeg -v error -y -framerate "$doubled" -i "$work/left/%05d.png" \
    -framerate "$doubled" -i "$work/right/%05d.png" -i "$input" \
    -filter_complex '[0:v][1:v]hstack[v]' -map '[v]' -map '2:a?' -c:a copy \
    -c:v libx264 -crf 16 -pix_fmt yuv420p "$test_dir/org_vs_gen.mp4"

awk '{ print $(NF - 1) }' "$work/log" | sort -n |
    awk '{ t[NR] = $1 } END { printf "generated %d frames, median %s ms, max %s ms\n", NR, t[int((NR + 1) / 2)], t[NR] }'
grep -c 'on the CPU' "$work/log" | sed 's/^/frames made on the CPU: /' || true
echo "$test_dir/org_vs_gen.mp4"
