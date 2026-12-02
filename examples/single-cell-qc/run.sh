#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -gt 1 ]; then
  printf 'Usage: bash examples/single-cell-qc/run.sh [REPLAY_BARCODE]\n' >&2
  exit 2
fi

demo=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$demo/../.." && pwd)
work="$demo/work"
archive="$work/pbmc3k.tar.gz"
matrix="$work/matrix"
results="$work/results"
url='https://cf.10xgenomics.com/samples/cell/pbmc3k/pbmc3k_filtered_gene_bc_matrices.tar.gz'
sha='847d6ebd9a1ec9a768f2be7e40ca42cbfe75ebeb6d76a4c24167041699dc28b5'

verify_archive() {
  local observed
  observed=$(shasum -a 256 "$1" | awk '{print $1}')
  if [ "$observed" != "$sha" ]; then
    printf 'The PBMC3k archive at %s failed SHA-256 verification.\n' "$1" >&2
    return 1
  fi
}

mkdir -p "$matrix" "$results"
if [ ! -f "$archive" ]; then
  download=$(mktemp "$work/pbmc3k-download.XXXXXX")
  trap 'rm -f -- "$download"' EXIT
  curl --fail --location --silent --show-error --proto '=https' --proto-redir '=https' \
    --connect-timeout 10 --max-time 90 --output "$download" "$url"
  verify_archive "$download"
  mv "$download" "$archive"
  trap - EXIT
else
  verify_archive "$archive"
fi

for file in matrix.mtx genes.tsv barcodes.tsv; do
  tar -xOzf "$archive" "filtered_gene_bc_matrices/hg19/$file" > "$matrix/$file"
done
Rscript --vanilla "$demo/metrics.R" "$matrix" "$work/metrics.tsv"

cd "$repo"
rustup run 1.99.0 cargo run --quiet --locked -p forthr --example single_cell_qc -- \
  compare "$work/metrics.tsv" "$results" "$@"
Rscript --vanilla "$demo/plot.R" "$results/all_cells.tsv" "$results/qc_comparison.png"
rustup run 1.99.0 cargo run --quiet --locked -p forthr --example single_cell_qc -- \
  replay "$results/replay.json"
printf 'Results are in %s\n' "$results"
