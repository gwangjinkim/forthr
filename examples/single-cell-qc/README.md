# Single-cell RNA-seq QC replay

Compare two quality-control policies on the public 10x Genomics PBMC3k dataset. Both Forth rules use the same observed metrics for all 2,700 barcodes. The only policy change is the mitochondrial cutoff.

| Policy | Detected genes | Mitochondrial fraction | Kept | Excluded |
| --- | --- | --- | ---: | ---: |
| Baseline | More than 200 and fewer than 2,500 | Strictly below 5% | 2,638 | 62 |
| Candidate | More than 200 and fewer than 2,500 | Strictly below 10% | 2,689 | 11 |

**51 barcodes changed from excluded to kept.** These cells passed the gene-count band and had mitochondrial fractions from about 5.035% to 9.177%. Both policies kept 2,638 cells and excluded 11. This is a cutoff sensitivity comparison of one library from one donor.

## Run the comparison

From the repository root, use Bash, R with the `Matrix` package, and the pinned Rust toolchain.

```sh
bash examples/single-cell-qc/run.sh
```

Give the script a barcode as its sole argument to choose the replay example. By default it selects the first changed barcode in lexical order. The script verifies the downloaded archive before reading it and writes local outputs to `examples/single-cell-qc/work/results/`.

| Output | Contents |
| --- | --- |
| `all_cells.tsv` | Every barcode, its input metrics, both verdicts, failed predicates, and fuel |
| `changed_cells.tsv` | The barcodes whose final verdict changed under the second policy |
| `qc_comparison.png` | Detected genes versus mitochondrial percentage, with changed cells highlighted |
| `replay.json` | One barcode, its recorded integer inputs, the portable dictionary, and both expected outcomes and trace digests |
| `replay_trace.json` | Full reference interpreter traces for the selected barcode and both policies |

## Estimate how composition changes

```sh
bash examples/single-cell-qc/run_cell_types.sh
```

This also runs the QC comparison and the one-barcode replay. The annotation step runs SingleR 2.12.0 on all 2,700 barcodes using the original UMI matrix and an external Human Primary Cell Atlas reference. The script uses an isolated local R library with R 4.5 and Bioconductor 3.22. It pins and checks the reference download from the [archived SingleR repository](https://raw.githubusercontent.com/dviraran/SingleR/adc4a0e4d5cfa79db18f3821f51a02cbd6484710/data/hpca.rda), SHA-256 `da8c44d359520657966335855d6d90b7a553498c95bd906f59188fbe4fd98923`. [SingleR method](https://www.nature.com/articles/s41590-018-0276-y), [Human Primary Cell Atlas](https://pubmed.ncbi.nlm.nih.gov/24053356/).

The run uses 281 atlas samples representing eight broad blood cell lineages and 17,217 matched gene symbols. Query rows with the same gene symbol are summed. SingleR uses classic markers, fine-tuning, and default pruning on the full barcode set. The same resulting label is then joined to both QC verdicts by barcode. Pruned labels remain `Unassigned`, including in the proportion denominators. The exported `score_margin` is SingleR’s `delta.next` score gap, and `unpruned_cell_type` preserves the best candidate label for inspection. These are reference-based estimates of broad types. [SingleR annotation diagnostics](https://www.bioconductor.org/books/release/SingleRBook/annotation-diagnostics.html)

| Estimated type | Newly kept at 10% | Share at 5% | Share at 10% | Change in percentage points |
| --- | ---: | ---: | ---: | ---: |
| T cells | 31 | 53.60% | 53.74% | +0.14 |
| Monocytes | 11 | 25.47% | 25.40% | −0.07 |
| B cells | 5 | 12.77% | 12.72% | −0.06 |
| Unassigned | 3 | 0.83% | 0.93% | +0.10 |
| NK cells | 1 | 6.90% | 6.81% | −0.09 |
| Platelets | 0 | 0.42% | 0.41% | −0.01 |

Deltas use unrounded proportions. The denominator grows from 2,638 to 2,689, so a type can gain cells and lose share. The proportions describe the retained barcodes in this one library.

The extension writes `annotated_changed_cells.tsv` with the 51 barcodes and their labels and scores, `annotated_all_cells.tsv` with the full barcode join, and `cell_type_proportions.tsv` and `cell_type_proportions.png` with the comparison.

## Replay a decision without the matrix

The [included replay](replay-example.json) uses barcode `AAAGATCTGGGCAA-1`. Its 552 detected genes pass the shared gene band, and 80 of 1,348 UMIs are mitochondrial (5.9347%). The baseline excludes it and the candidate keeps it.

```sh
rustup run 1.99.0 cargo run --locked -p forthr --example single_cell_qc -- \
  replay examples/single-cell-qc/replay-example.json
```

A fresh process restores and reverifies the recorded dictionary and checks the saved metric digest. Both policies call `mt-limit`, but the baseline retains version 3, which returns 5, and the candidate calls version 5, which returns 10. The replay checks both reasons and all 30 reference trace events per policy. Each run consumes 30 of its 64 fuel units. Add `--features wasm,jit` after `-p forthr` to check verdicts, reasons, and fuel through the two optional backends as well.

## Data and method

The source is [10x Genomics, 3k PBMCs from a Healthy Donor](https://www.10xgenomics.com/datasets/3-k-pbm-cs-from-a-healthy-donor-1-standard-1-0-0), licensed [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The [filtered count archive](https://cf.10xgenomics.com/samples/cell/pbmc3k/pbmc3k_filtered_gene_bc_matrices.tar.gz) contains 32,738 hg19 gene rows and 2,700 Cell Ranger-called barcodes before the two demo policies. Its SHA-256 is `847d6ebd9a1ec9a768f2be7e40ca42cbfe75ebeb6d76a4c24167041699dc28b5`. The demo's tables and figure are derived from that dataset.

R 4.5.2 and Matrix 1.7.4 read the sparse UMI matrix. Detected genes are features with positive counts. Mitochondrial UMIs are counts in rows whose gene symbol starts with `MT-`. All supplied features are eligible for these calculations. The baseline uses the strict cutoffs from the [Seurat PBMC3k tutorial](https://satijalab.org/seurat/archive/v4.3/pbmc3k_tutorial), applied to the complete feature rows in the supplied matrix. The tutorial filters features separately when it creates a Seurat object. The 10% candidate is a sensitivity scenario.

Forth returns three Booleans per policy, for the gene band, mitochondrial cutoff, and final decision. The comparison uses integer cross-multiplication (`100 * mitochondrial_umis < cutoff * total_umis`), so the displayed percentage rounding cannot move a cell across a boundary. A direct Rust predicate checked both decisions on every cell. An independent R calculation also reproduced the full set of verdicts. The raw archive and generated results are kept under the demo's ignored `work/` folder.

The same metric rows and barcodes also serve as runtime inputs to the shared Forth QC filter and barcode lookup benchmark. The comparison includes both Rust execution modes, SBCL Lisp-Forth, Gforth, pForth, and ccforth. [PBMC3k timing results and reproduction](../../docs/PERFORMANCE-FORTH2012.md#pbmc3k-predicate-mask-tuning)
