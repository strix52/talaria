#!/usr/bin/env bash
# Rebuilds the bundled OpenMono Kinky files from the official OpenMono
# release: Latin, Greek, punctuation, currency, arrows, maths, technical
# symbols and box drawing, with the ligatures (calt, liga, dlig, clig)
# taken out so `->`, `=>` and `!=` show as their own characters.
#
# Needs fonttools (`python -m pip install fonttools`).
# Usage: scripts/subset-mono-font.sh <openmono checkout>/fonts/OpenMonoKinky/ttf
set -euo pipefail

src=${1:?path to OpenMono's fonts/OpenMonoKinky/ttf}
out="$(dirname "$0")/../apps/linows/gpui/fonts/OpenMonoKinky"
unicodes="U+0020-007E,U+00A0-017F,U+0192,U+0218-021B,U+02C6-02DD,U+0370-03FF,U+2000-206F,U+20A0-20CF,U+2100-214F,U+2190-21FF,U+2200-22FF,U+2300-23FF,U+2500-25FF,U+FFFD"

for weight in Regular SemiBold Bold; do
  pyftsubset "$src/OpenMonoKinky-$weight.ttf" \
    --unicodes="$unicodes" \
    --layout-features-='calt,liga,dlig,clig' \
    --name-IDs='*' --name-languages='*' --notdef-outline \
    --output-file="$out/OpenMonoKinky-$weight.ttf"
done
