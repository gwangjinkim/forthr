args <- commandArgs(trailingOnly = TRUE)
if (length(args) != 4L) {
  stop("Usage: Rscript annotate.R INPUT_DIR HPCA.rda R_LIBRARY OUTPUT.tsv", call. = FALSE)
}
.libPaths(c(normalizePath(args[[3L]], mustWork = TRUE), .libPaths()))
if (!requireNamespace("SingleR", quietly = TRUE) ||
    as.character(packageVersion("SingleR")) != "2.12.0") {
  stop("This annotation uses SingleR 2.12.0", call. = FALSE)
}

input <- args[[1L]]
genes <- read.delim(file.path(input, "genes.tsv"), header = FALSE,
                    colClasses = "character", quote = "", comment.char = "")
barcodes <- readLines(file.path(input, "barcodes.tsv"))
counts <- Matrix::readMM(file.path(input, "matrix.mtx"))
if (ncol(genes) < 2L || !identical(dim(counts), c(nrow(genes), length(barcodes))) ||
    anyNA(genes[[2L]]) || any(!nzchar(genes[[2L]])) ||
    anyDuplicated(barcodes) || !length(barcodes) || any(!nzchar(barcodes))) {
  stop("Gene rows or barcode columns disagree with the query matrix", call. = FALSE)
}
if (any(!is.finite(counts@x) | counts@x < 0 | counts@x != floor(counts@x))) {
  stop("Query counts must be nonnegative integers", call. = FALSE)
}

reference <- new.env(parent = emptyenv())
load(args[[2L]], envir = reference)
hpca <- reference$hpca
if (!identical(dim(hpca$data), c(19363L, 713L)) ||
    anyNA(hpca$main_types) || anyNA(rownames(hpca$data)) ||
    length(hpca$main_types) != ncol(hpca$data) || anyDuplicated(rownames(hpca$data))) {
  stop("Unexpected Human Primary Cell Atlas reference schema", call. = FALSE)
}

# Match gene symbols across the two platforms. Sum query rows sharing a symbol
# so duplicate symbols cannot be resolved by whichever row happens to come first.
shared_rows <- which(genes[[2L]] %in% rownames(hpca$data))
symbols <- genes[[2L]][shared_rows]
shared_symbols <- unique(symbols)
if (length(shared_symbols) < 1000L) {
  stop("Query and reference lack sufficient shared gene symbols", call. = FALSE)
}
collapse <- Matrix::sparseMatrix(
  i = match(symbols, shared_symbols), j = shared_rows, x = 1,
  dims = c(length(shared_symbols), nrow(counts))
)
query <- collapse %*% methods::as(counts, "CsparseMatrix")
dimnames(query) <- list(shared_symbols, barcodes)
if (any(Matrix::colSums(query) == 0)) {
  stop("A query barcode has zero counts across shared genes", call. = FALSE)
}

# Use blood lineages from the independently labeled atlas. Keep granulocytes
# and erythroid cells in the reference so they can appear in the results.
blood_labels <- c(
  B_cell = "B cells", DC = "Dendritic cells", Erythroblast = "Erythroid cells",
  Monocyte = "Monocytes", NK_cell = "NK cells", Neutrophil = "Neutrophils",
  Neutrophils = "Neutrophils", Platelets = "Platelets", T_cells = "T cells"
)
reference_labels <- unname(blood_labels[hpca$main_types])
reference_cols <- !is.na(reference_labels)
if (!setequal(unique(reference_labels[reference_cols]), unname(blood_labels))) {
  stop("The reference is missing a supported blood lineage", call. = FALSE)
}
prediction <- SingleR::SingleR(
  test = query,
  ref = hpca$data[shared_symbols, reference_cols, drop = FALSE],
  labels = reference_labels[reference_cols],
  de.method = "classic",
  fine.tune = TRUE,
  prune = TRUE,
  BPPARAM = BiocParallel::SerialParam()
)
if (!identical(rownames(prediction), barcodes) || anyNA(prediction$labels)) {
  stop("The classifier did not return one candidate label for every barcode", call. = FALSE)
}
labels <- prediction$pruned.labels
labels[is.na(labels)] <- "Unassigned"
result <- data.frame(
  barcode = barcodes,
  cell_type = labels,
  unpruned_cell_type = prediction$labels,
  score_margin = prediction$delta.next
)
output <- args[[4L]]
temporary <- tempfile("cell-types-", tmpdir = dirname(output))
tryCatch({
  write.table(result, temporary, sep = "\t", quote = FALSE, row.names = FALSE, na = "NA")
  if (!file.rename(temporary, output)) {
    stop("Could not publish the validated annotation table", call. = FALSE)
  }
}, finally = unlink(temporary))
cat(sprintf("SingleR %s annotated %d barcodes against %d reference samples and %d shared genes.\n",
            as.character(packageVersion("SingleR")), nrow(result), sum(reference_cols),
            length(shared_symbols)))
cat(sprintf("Unassigned after pruning: %d.\n", sum(labels == "Unassigned")))
