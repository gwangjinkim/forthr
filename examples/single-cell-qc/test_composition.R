args <- commandArgs(trailingOnly = TRUE)
if (length(args) != 1L) stop("Usage: Rscript test_composition.R PATH_TO_COMPOSITION.R")
source(args[[1L]])

verdicts <- data.frame(
  barcode = c("bc1", "bc2", "bc3", "bc4", "bc5"),
  baseline_keep = c(TRUE, TRUE, FALSE, FALSE, FALSE),
  candidate_keep = c(TRUE, FALSE, TRUE, TRUE, FALSE)
)
annotations <- data.frame(
  barcode = c("bc5", "bc4", "bc2", "bc1", "bc3"),
  cell_type = c("T", "Unassigned", "B", "T", "B"),
  unpruned_cell_type = c("T", "B", "B", "T", "B"),
  score_margin = rep(0.2, 5)
)

comparison <- compare_composition(verdicts, annotations)
stopifnot(
  identical(comparison$changed$barcode, c("bc2", "bc3", "bc4")),
  identical(comparison$changed$cell_type, c("B", "B", "Unassigned")),
  identical(comparison$changed$qc_transition, c("keep_to_exclude", "exclude_to_keep", "exclude_to_keep"))
)
proportions <- comparison$proportions
stopifnot(
  identical(proportions$baseline_count[match(c("B", "T", "Unassigned"), proportions$cell_type)], c(1L, 1L, 0L)),
  identical(proportions$candidate_count[match(c("B", "T", "Unassigned"), proportions$cell_type)], c(1L, 1L, 1L)),
  abs(proportions$candidate_percent[proportions$cell_type == "Unassigned"] - 100 / 3) < 1e-10,
  abs(sum(proportions$baseline_percent) - 100) < 1e-10,
  abs(sum(proportions$candidate_percent) - 100) < 1e-10,
  inherits(try(compare_composition(verdicts, annotations[-1L, ]), silent = TRUE), "try-error"),
  inherits(try(compare_composition(verdicts, rbind(annotations, annotations[1L, ])), silent = TRUE), "try-error")
)
cat("Barcode joins, both verdict transitions and Unassigned denominators passed.\n")

verify_one_way_plot <- function() {
  verdicts$candidate_keep[verdicts$baseline_keep] <- TRUE
  one_way <- compare_composition(verdicts, annotations)$proportions
  stopifnot(sum(one_way$newly_kept) == 2L, sum(one_way$newly_excluded) == 0L)
  path <- tempfile(fileext = ".png")
  on.exit(unlink(path), add = TRUE)
  plot_composition(one_way, path)
  stopifnot(file.info(path)$size > 0)
}
verify_one_way_plot()
cat("The one-way cutoff comparison figure rendered.\n")
