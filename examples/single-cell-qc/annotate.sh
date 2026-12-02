#!/usr/bin/env bash
set -euo pipefail

demo=$(cd "$(dirname "$0")" && pwd)
work="$demo/work/annotation"
matrix="$demo/work/matrix"
ref="$work/hpca.rda"
library="$work/R-library"
ref_url='https://raw.githubusercontent.com/dviraran/SingleR/adc4a0e4d5cfa79db18f3821f51a02cbd6484710/data/hpca.rda'
ref_sha='da8c44d359520657966335855d6d90b7a553498c95bd906f59188fbe4fd98923'

if [ ! -f "$matrix/matrix.mtx" ]; then
  printf 'Run bash examples/single-cell-qc/run.sh to prepare the count matrix.\n' >&2
  exit 1
fi
mkdir -p "$library"

verify_reference() {
  local observed
  observed=$(shasum -a 256 "$1" | awk '{print $1}')
  if [ "$observed" != "$ref_sha" ]; then
    printf 'The HPCA reference at %s failed SHA-256 verification.\n' "$1" >&2
    return 1
  fi
}

if [ ! -f "$ref" ]; then
  download=$(mktemp "$work/hpca-download.XXXXXX")
  trap 'rm -f -- "$download"' EXIT
  curl --fail --location --silent --show-error --proto '=https' --proto-redir '=https' \
    --connect-timeout 10 --max-time 120 --output "$download" "$ref_url"
  verify_reference "$download"
  mv "$download" "$ref"
  trap - EXIT
else
  verify_reference "$ref"
fi

Rscript --vanilla -e '
  library_path <- commandArgs(trailingOnly = TRUE)[[1L]]
  .libPaths(c(library_path, .libPaths()))
  installed <- requireNamespace("SingleR", quietly = TRUE)
  if (installed && as.character(packageVersion("SingleR")) == "2.12.0") quit()
  if (!requireNamespace("BiocManager", quietly = TRUE)) {
    install.packages("BiocManager", lib = library_path, repos = "https://cran.r-project.org")
  }
  options(repos = c(CRAN = "https://cran.r-project.org"), timeout = 120L)
  BiocManager::install("SingleR", lib = library_path, version = "3.22",
                       ask = FALSE, update = FALSE, force = installed)
' "$library"

Rscript --vanilla "$demo/annotate.R" "$matrix" "$ref" "$library" "$work/cell_types.tsv"
