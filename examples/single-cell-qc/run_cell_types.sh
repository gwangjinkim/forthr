#!/usr/bin/env bash
set -euo pipefail

demo=$(cd "$(dirname "$0")" && pwd)
work="$demo/work"
results="$work/results"

bash "$demo/run.sh" "$@"
bash "$demo/annotate.sh"
Rscript --vanilla "$demo/composition.R" \
  "$results/all_cells.tsv" "$work/annotation/cell_types.tsv" "$results"
printf 'Cell-type tables and figure are in %s\n' "$results"
