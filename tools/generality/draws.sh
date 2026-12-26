#!/usr/bin/env bash
# The exam again and again, each time with other places drawn: a rule that
# misses one place in ten passes a single exam now and then. Run by mounted.sh,
# which puts the system at $ROOT:
#
#   mounted.sh <disk.raw> <disk.json> bash draws.sh <look> [<how many>]
#
# As many run side by side as there are processors, and memory for. Prints a
# line for each rule that was not seen to notice everything, also one that could
# not be examined, and at the end how many exams there were. Ends with 1 when
# there is one, and with 2 when an exam did not come to its end.
set -euo pipefail
look=$1 many=${2:-20}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export look work ROOT PARTITIONS=${PARTITIONS:-}
one() { # draw
  mkdir "$work/copies$1"
  "$look" "$ROOT" ${PARTITIONS:+--partitions "$PARTITIONS"} --exam "$work/copies$1" --missed "$work/$1.each" --draw "$1" >"$work/$1.json.part"
  mv "$work/$1.json.part" "$work/$1.json"
  rm -rf "$work/copies$1"
}
export -f one
at_once=$(bash "$(dirname "$0")/at-once.sh")
seq 1 "$many" | xargs -P "$at_once" -I DRAW bash -euo pipefail -c 'one DRAW' || true
for draw in $(seq 1 "$many"); do
  [ -s "$work/$draw.json" ] || { echo "draws: exam $draw did not come to its end" >&2; exit 2; }
  # Every rule that has something to say here and was not seen to notice all.
  jq -r --arg draw "$draw" '.rules[] | select(.exam != "noticed" and (.outcome != "not_applicable" or (.noticed // 0) + (.noticed_alone // 0) < (.planted // 0) + (.planted_alone // 0))) | "\(.id), draw \($draw) (\(.exam)): \(.note)"' "$work/$draw.json" >>"$work/missed"
  sed "s/^/- draw $draw: /" "$work/$draw.each" >>"$work/each-missed"
  jq '[.rules[] | (.planted // 0) + (.planted_alone // 0)] | add' "$work/$draw.json" >>"$work/planted"
done
cat "$work/missed"
# Which they were, each of them: a note has only the first.
head -100 "$work/each-missed"
echo "SUMMARY $many exams, $(awk '{ all += $1 } END { print all }' "$work/planted") planted defects, $(wc -l <"$work/missed" | tr -d ' ') times a rule was not seen to notice all of its own"
[ ! -s "$work/missed" ]
