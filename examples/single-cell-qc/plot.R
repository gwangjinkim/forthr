args <- commandArgs(trailingOnly = TRUE)
if (length(args) != 2L) stop("Usage: Rscript plot.R ALL_CELLS.tsv FIGURE.png", call. = FALSE)

cells <- read.delim(args[[1L]], colClasses = "character")
required <- c("detected_genes", "mitochondrial_percent", "baseline_keep", "candidate_keep")
if (!nrow(cells) || !all(required %in% names(cells))) {
  stop("Expected nonempty cell data with metrics and both verdicts", call. = FALSE)
}
genes <- as.numeric(cells$detected_genes)
mitochondrial <- as.numeric(cells$mitochondrial_percent)
baseline <- tolower(cells$baseline_keep)
candidate <- tolower(cells$candidate_keep)
if (any(!is.finite(genes)) || any(!is.finite(mitochondrial)) ||
    any(genes < 0) || any(mitochondrial < 0 | mitochondrial > 100) ||
    !all(c(baseline, candidate) %in% c("true", "false"))) {
  stop("Invalid metrics or verdicts in the plot input", call. = FALSE)
}

group <- ifelse(baseline != candidate, 3L, ifelse(baseline == "true", 2L, 1L))
colors <- c("#86919A", "#227A91", "#CC4C25")
labels <- sprintf(
  "%s (%s)",
  c("Excluded by both", "Kept by both", "Verdict changed"),
  format(tabulate(group, nbins = 3L), big.mark = ",", trim = TRUE)
)

draw_panel <- function(xlim, ylim, title) {
  plot(
    genes, mitochondrial, type = "n", xlim = xlim, ylim = ylim,
    main = title, xlab = "Detected genes per cell", ylab = "Mitochondrial UMIs (%)",
    xaxs = "i", yaxs = "i", las = 1, bty = "l", cex.main = 1.05
  )
  abline(v = c(200, 2500), h = c(5, 10), lty = 2, col = "#4C5361", lwd = 1)
  for (index in seq_along(colors)) {
    selected <- group == index
    points(
      genes[selected], mitochondrial[selected], pch = 16,
      col = adjustcolor(colors[[index]], alpha.f = c(0.48, 0.42, 0.9)[[index]]),
      cex = c(0.6, 0.54, 0.86)[[index]]
    )
  }
}

png(args[[2L]], width = 1560, height = 880, res = 150)
par(oma = c(2.8, 0, 3.1, 0), mar = c(4.6, 4.9, 2.6, 0.8), mfrow = c(1, 2),
    col.axis = "#252F3D", col.lab = "#252F3D", col.main = "#252F3D")
draw_panel(c(0, max(2600, genes * 1.025)), c(0, max(12, mitochondrial * 1.025)), "All cells")
legend("topright", legend = labels, pch = 16, col = colors,
       bg = "white", box.col = "white", cex = 0.8)
zoom_x <- c(0, 2800)
zoom_y <- c(0, 13)
draw_panel(zoom_x, zoom_y, "Detail around the QC cutoffs")
text(2740, c(5.3, 10.3), c("5%", "10%"), adj = 1, cex = 0.76, col = "#4C5361")
outside <- sum(genes > zoom_x[[2L]] | mitochondrial > zoom_y[[2L]])
mtext(
  sprintf("Dashed lines show gene and mitochondrial cutoffs. The detail omits %s cells.",
          format(outside, big.mark = ",", trim = TRUE)),
  side = 1, outer = TRUE, line = 0.55, cex = 0.77, col = "#4C5361"
)
mtext("PBMC3k cell verdicts under two QC policies", side = 3, outer = TRUE,
      line = 1.1, cex = 1.35, font = 2, col = "#252F3D")
invisible(dev.off())
