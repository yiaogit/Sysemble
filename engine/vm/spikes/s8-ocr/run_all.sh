#!/usr/bin/env bash
# Re-runnable S8 measurement driver. Add frames to frames.tsv; re-run this.
set -u
set -o pipefail
HERE=$(cd "$(dirname "$0")" && pwd -P)
ROOT=$(cd "$HERE/../../../.." && pwd -P)
OCR="$HERE/bin/ocr"
RESULTS="$HERE/results"
RAW="$RESULTS/raw"
mkdir -p "$RESULTS" "$RAW" "$HERE/.module-cache" "$HERE/bin"
if [ ! -x "$OCR" ] || [ "$HERE/ocr.swift" -nt "$OCR" ]; then
  echo "building OCR ..."
  swiftc -O -module-cache-path "$HERE/.module-cache" "$HERE/ocr.swift" -o "$OCR" || exit 1
fi
rm -rf "$RAW"; mkdir -p "$RAW"
: >"$RESULTS/timings.tsv"
: >"$RESULTS/warmups.tsv"
: >"$RESULTS/conditions.txt"
CONDITIONS=(
  "accurate|1|0|0|0|accurate-s1-orig-lang0"
  "accurate|1|0|0|1|accurate-s1-orig-lang1"
  "accurate|1|0|1|0|accurate-s1-invert-lang0"
  "accurate|1|0|1|1|accurate-s1-invert-lang1"
  "accurate|2|0|0|0|accurate-s2n-orig-lang0"
  "accurate|2|0|0|1|accurate-s2n-orig-lang1"
  "accurate|2|0|1|0|accurate-s2n-invert-lang0"
  "accurate|2|0|1|1|accurate-s2n-invert-lang1"
  "accurate|2|1|0|0|accurate-s2s-orig-lang0"
  "accurate|2|1|0|1|accurate-s2s-orig-lang1"
  "accurate|2|1|1|0|accurate-s2s-invert-lang0"
  "accurate|2|1|1|1|accurate-s2s-invert-lang1"
  "fast|1|0|0|0|fast-s1-orig-lang0"
  "fast|1|0|0|1|fast-s1-orig-lang1"
  "fast|1|0|1|0|fast-s1-invert-lang0"
  "fast|1|0|1|1|fast-s1-invert-lang1"
  "fast|2|0|0|0|fast-s2n-orig-lang0"
  "fast|2|0|0|1|fast-s2n-orig-lang1"
  "fast|2|0|1|0|fast-s2n-invert-lang0"
  "fast|2|0|1|1|fast-s2n-invert-lang1"
  "fast|2|1|0|0|fast-s2s-orig-lang0"
  "fast|2|1|0|1|fast-s2s-orig-lang1"
  "fast|2|1|1|0|fast-s2s-invert-lang0"
  "fast|2|1|1|1|fast-s2s-invert-lang1"
)
for c in "${CONDITIONS[@]}"; do printf '%s\n' "$c" >>"$RESULTS/conditions.txt"; done
run_one() { # seconds image out args...
  local image=$1 out=$2; shift 2
  "$OCR" --image "$image" "$@" >"$out" 2>"$out.err"
}
while IFS='|' read -r category image truth note; do
  case "$category" in ''|'#'*) continue ;; esac
  id=$(basename "$image" .png)
  echo "== $id ($category) =="
  for c in "${CONDITIONS[@]}"; do
    IFS='|' read -r level scale smooth invert lang name <<<"$c"
    args=(--level "$level" --scale "$scale")
    [ "$smooth" = "1" ] && args+=(--smooth)
    [ "$invert" = "1" ] && args+=(--invert)
    [ "$lang" = "1" ] && args+=(--language-correction)
    # One warm-up, discarded from timing; then five timed runs.
    if ! run_one "$ROOT/$image" "$RESULTS/warmup.json" "${args[@]}"; then
      echo "ocr warmup failed: $id $name" >&2; exit 1
    fi
    warm=$(jq -r '.elapsed_ms' "$RESULTS/warmup.json")
    printf '%s\t%s\t%s\n' "$id" "$name" "$warm" >>"$RESULTS/warmups.tsv"
    for n in 1 2 3 4 5; do
      if ! run_one "$ROOT/$image" "$RAW/${id}__${name}__${n}.json" "${args[@]}"; then
        echo "ocr failed: $id $name run$n" >&2; exit 1
      fi
      ms=$(jq -r '.elapsed_ms' "$RAW/${id}__${name}__${n}.json")
      printf '%s\t%s\t%s\t%s\n' "$id" "$name" "$n" "$ms" >>"$RESULTS/timings.tsv"
    done
  done
done <"$HERE/frames.tsv"
python3 "$HERE/score.py" || exit 1
echo "wrote $RESULTS/summary.json and $RESULTS/results.md"
