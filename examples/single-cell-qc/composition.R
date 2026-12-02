compare_composition <- function(verdicts, annotations) {
  decision_fields <- c("barcode", "baseline_keep", "candidate_keep")
  annotation_fields <- c("barcode", "cell_type", "unpruned_cell_type", "score_margin")
  if (!nrow(verdicts) || !nrow(annotations) ||
      !all(decision_fields %in% names(verdicts)) ||
      !all(annotation_fields %in% names(annotations))) {
    stop("Expected nonempty verdict and annotation tables with their required columns", call. = FALSE)
  }
  if (anyNA(verdicts$barcode) || anyNA(annotations$barcode) ||
      any(!nzchar(verdicts$barcode)) || any(!nzchar(annotations$barcode)) ||
      anyDuplicated(verdicts$barcode) || anyDuplicated(annotations$barcode) ||
      !setequal(verdicts$barcode, annotations$barcode)) {
    stop("Verdicts and annotations must cover exactly the same unique barcodes", call. = FALSE)
  }
  aligned <- annotations[match(verdicts$barcode, annotations$barcode), , drop = FALSE]
  for (name in c("cell_type", "unpruned_cell_type")) {
    labels <- aligned[[name]]
    if (anyNA(labels) || any(!nzchar(trimws(labels))) || any(grepl("[\t\r\n]", labels))) {
      stop("Annotations must name a cell type or explicitly use Unassigned", call. = FALSE)
    }
  }
  parse_verdict <- function(values) {
    flags <- tolower(as.character(values))
    if (!all(flags %in% c("true", "false"))) {
      stop("Keep verdicts must be true or false", call. = FALSE)
    }
    flags == "true"
  }
  before <- parse_verdict(verdicts$baseline_keep)
  after <- parse_verdict(verdicts$candidate_keep)
  if (!any(before) || !any(after)) {
    stop("Both policies must retain cells to calculate proportions", call. = FALSE)
  }

  added <- !before & after
  removed <- before & !after
  cell_types <- sort(unique(aligned$cell_type))
  bins <- match(aligned$cell_type, cell_types)
  tally <- function(mask) tabulate(bins[mask], nbins = length(cell_types))
  before_count <- tally(before)
  after_count <- tally(after)
  added_count <- tally(added)
  removed_count <- tally(removed)
  stopifnot(identical(before_count + added_count - removed_count, after_count))
  before_percent <- 100 * before_count / sum(before)
  after_percent <- 100 * after_count / sum(after)

  proportions <- data.frame(
    cell_type = cell_types,
    input_count = tabulate(bins, nbins = length(cell_types)),
    baseline_count = before_count,
    candidate_count = after_count,
    newly_kept = added_count,
    newly_excluded = removed_count,
    baseline_percent = before_percent,
    candidate_percent = after_percent,
    change_percentage_points = after_percent - before_percent
  )
  annotated <- cbind(verdicts, aligned[setdiff(names(aligned), "barcode")])
  annotated$qc_transition <- ifelse(added, "exclude_to_keep",
                                    ifelse(removed, "keep_to_exclude",
                                           ifelse(before, "keep_both", "exclude_both")))
  changed <- annotated[added | removed, , drop = FALSE]
  list(annotated = annotated, changed = changed, proportions = proportions)
}

plot_composition <- function(proportions, output) {
  shown <- proportions$baseline_count + proportions$candidate_count > 0L
  data <- proportions[shown, , drop = FALSE]
  data <- data[order(-data$newly_kept - data$newly_excluded, -data$baseline_count, data$cell_type), ]
  y <- rev(seq_len(nrow(data)))
  rows <- c(0.5, length(y) + 0.5)
  before_n <- sum(data$baseline_count)
  after_n <- sum(data$candidate_count)
  ink <- "#263244"
  grid <- "#E2E7ED"
  positive <- "#187880"
  negative <- "#9A3958"
  newly_kept <- "#CC4C25"

  png(output, width = 1680, height = max(820, 460 + 47 * length(y)), res = 145)
  on.exit(invisible(dev.off()), add = TRUE)
  par(mfrow = c(1, 2), oma = c(2.8, 0, 4.4, 0),
      mar = c(4.7, 8.3, 3.0, 1.6), col.axis = ink, col.lab = ink, col.main = ink)

  draw_frame <- function(xlim, title, xlabel, labels) {
    plot(0, 0, type = "n", xlim = xlim, ylim = rows, axes = FALSE,
         main = title, xlab = "", ylab = "", xaxs = "i", yaxs = "i")
    abline(h = seq(1.5, length(y) + 0.5, by = 1), col = grid)
    abline(v = 0, col = "#607084", lwd = 1.1)
    axis(1, las = 1, col = grid, col.ticks = grid)
    axis(2, at = y, labels = labels, las = 1, tick = FALSE, cex.axis = 0.85)
    mtext(xlabel, side = 1, line = 2.65, col = ink, cex = 0.95)
  }

  max_newly_kept <- max(data$newly_kept, 1L)
  max_newly_excluded <- max(data$newly_excluded, 0L)
  xlim <- c(if (max_newly_excluded) -1.25 * max_newly_excluded else 0, 1.25 * max_newly_kept)
  draw_frame(xlim, "Cells whose verdict changed", "Number of barcodes", data$cell_type)
  segments(0, y, data$newly_kept, y, col = newly_kept, lwd = 7, lend = "butt")
  segments(0, y, -data$newly_excluded, y, col = negative, lwd = 7, lend = "butt")
  added <- data$newly_kept > 0L
  removed <- data$newly_excluded > 0L
  if (any(added)) {
    text(data$newly_kept[added], y[added], data$newly_kept[added], pos = 4, cex = 0.8, col = ink)
  }
  if (any(removed)) {
    text(-data$newly_excluded[removed], y[removed], data$newly_excluded[removed],
         pos = 2, cex = 0.8, col = ink)
  }

  delta <- data$change_percentage_points
  limit <- max(0.1, max(abs(delta))) * 1.43
  draw_frame(c(-limit, limit), "Change in share of kept cells", "Percentage points", data$cell_type)
  colors <- ifelse(delta >= 0, positive, negative)
  segments(0, y, delta, y, col = colors, lwd = 2.5)
  points(delta, y, col = colors, pch = 16, cex = 0.95)
  text(delta, y, sprintf("%+.2f", delta), pos = ifelse(delta >= 0, 4, 2),
       cex = 0.78, col = ink, offset = 0.5)

  mtext("PBMC3k estimated cell-type composition after QC", side = 3, outer = TRUE,
        line = 2.5, font = 2, col = ink, cex = 1.32)
  mtext(sprintf("Baseline <5%% kept %s   |   Candidate <10%% kept %s",
                format(before_n, big.mark = ","), format(after_n, big.mark = ",")),
        side = 3, outer = TRUE, line = 1.0, col = ink, cex = 0.95)
  mtext("Orange bars show barcodes newly kept by the candidate. Shares include Unassigned.",
        side = 1, outer = TRUE, line = 0.6, col = ink, cex = 0.77)
}

main <- function(args) {
  if (length(args) != 3L) {
    stop("Usage: Rscript composition.R ALL_CELLS.tsv CELL_TYPES.tsv OUTPUT_DIR", call. = FALSE)
  }
  verdicts <- read.delim(args[[1L]], colClasses = "character", check.names = FALSE)
  annotations <- read.delim(args[[2L]], colClasses = "character", check.names = FALSE)
  comparison <- compare_composition(verdicts, annotations)

  output <- args[[3L]]
  dir.create(output, recursive = TRUE, showWarnings = FALSE)
  write_tsv <- function(data, path) {
    write.table(data, file.path(output, path), sep = "\t", row.names = FALSE,
                quote = FALSE, na = "NA")
  }
  write_tsv(comparison$annotated, "annotated_all_cells.tsv")
  write_tsv(comparison$changed, "annotated_changed_cells.tsv")
  write_tsv(comparison$proportions, "cell_type_proportions.tsv")
  plot_composition(comparison$proportions, file.path(output, "cell_type_proportions.png"))
  cat(sprintf("Matched %d barcodes with frozen labels and annotated %d verdict changes.\n",
              nrow(comparison$annotated), nrow(comparison$changed)))
}

if (sys.nframe() == 0L) main(commandArgs(trailingOnly = TRUE))
