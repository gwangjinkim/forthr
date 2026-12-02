args <- commandArgs(trailingOnly = TRUE)
if (length(args) != 2L) stop("Usage: Rscript metrics.R INPUT_DIR METRICS.tsv", call. = FALSE)
if (!requireNamespace("Matrix", quietly = TRUE)) stop("R package Matrix is required", call. = FALSE)

input <- args[[1L]]
genes <- read.delim(
  file.path(input, "genes.tsv"), header = FALSE, colClasses = "character",
  quote = "", comment.char = "", na.strings = character()
)
barcodes <- readLines(file.path(input, "barcodes.tsv"))
counts <- Matrix::readMM(file.path(input, "matrix.mtx"))

if (ncol(genes) < 2L || !identical(dim(counts), c(nrow(genes), length(barcodes)))) {
  stop("Gene and barcode dimensions disagree with the count matrix", call. = FALSE)
}
if (anyNA(genes[[1L]]) || anyNA(genes[[2L]]) ||
    any(!nzchar(trimws(genes[[1L]]))) || any(!nzchar(trimws(genes[[2L]]))) ||
    anyDuplicated(genes[[1L]]) > 0L) {
  stop("Gene IDs and symbols must be present and gene IDs must be unique", call. = FALSE)
}
if (!length(barcodes) || any(!nzchar(barcodes)) ||
    any(grepl("[[:space:]]", barcodes)) || anyDuplicated(barcodes) > 0L) {
  stop("Barcodes must be nonempty, whitespace-free, and unique", call. = FALSE)
}
if (!methods::is(counts, "sparseMatrix") || !"x" %in% methods::slotNames(counts) ||
    !is.numeric(counts@x) || any(!is.finite(counts@x)) ||
    any(counts@x < 0 | counts@x != floor(counts@x))) {
  stop("The count matrix must contain nonnegative integer counts", call. = FALSE)
}

# Compressed columns sum duplicate coordinates and drop explicit zeros before counting genes.
counts <- Matrix::drop0(methods::as(counts, "CsparseMatrix"))
mitochondrial <- startsWith(genes[[2L]], "MT-")
if (!any(mitochondrial)) stop("No human mitochondrial gene symbols start with MT-", call. = FALSE)

total <- Matrix::colSums(counts)
mitochondrial_total <- Matrix::colSums(counts[mitochondrial, , drop = FALSE])
if (any(total <= 0 | total >= 2^53)) {
  stop("Cell UMI totals must be positive and exactly representable", call. = FALSE)
}

metrics <- data.frame(
  barcode = barcodes,
  detected_genes = diff(counts@p),
  total_umis = sprintf("%.0f", total),
  mitochondrial_umis = sprintf("%.0f", mitochondrial_total)
)
write.table(metrics, args[[2L]], sep = "\t", row.names = FALSE, quote = FALSE)
