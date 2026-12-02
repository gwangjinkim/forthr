# Forth 2012 performance

`forth standard` runs Forthling 0.2.5 under the native Rust CLI and can compile eligible regions with Cranelift. The same programs run on SBCL Lisp-Forth, Gforth fast, pForth, and ccforth. The comparisons use the real PBMC3k and PBMC68k datasets and a separate set of synthetic workloads.

## Sixteen versus eight independent searches

Sixteen lanes used the same shared probe loop and the same Forth programs, queries, and rank accounting as eight. The larger group increased the timed PBMC68k region from 2,140 to 4,152 bytes. Packing a lane's two bounds into a single cell used 4,584 bytes and was slower than eight lanes on both datasets in the pilot. The main branch uses one eight-lane configuration.

Warm median microseconds per complete pass on the Apple M3 Max. The comparison used 18 measured groups per engine and workload and reversed process order for the second repetition. Groups contained 64 passes on PBMC3k and four passes on PBMC68k. [PBMC3k samples](../benchmarks/standard/pbmc3k/sixteen-lane-pbmc3k-aarch64-macos.csv) · [PBMC68k samples](../benchmarks/standard/pbmc3k/sixteen-lane-pbmc68k-aarch64-macos.csv)

| Engine | PBMC3k QC | PBMC3k lookup | PBMC68k QC | PBMC68k lookup |
| --- | ---: | ---: | ---: | ---: |
| Rust Cranelift, eight lanes | 1.563 | 12.633 | 40.000 | 675.125 |
| Rust Cranelift, sixteen lanes | 1.578 | 14.781 | 40.000 | 619.875 |
| ccforth | 2.711 | 53.320 | 51.625 | 1,631.000 |
| SBCL Lisp-Forth | 7.875 | 154.609 | 196.875 | 8,198.750 |
| Gforth fast | 14.180 | 274.906 | 360.000 | 10,798.125 |
| pForth | 259.328 | 1,744.227 | 7,036.125 | 64,717.500 |
| Rust interpreter | 624.484 | 4,469.891 | 15,826.250 | 155,308.375 |

Sixteen lanes took 8.2% less time on PBMC68k and 17.0% more on PBMC3k. The larger region and the smaller dataset's slowdown favored eight as the shared configuration. All 504 samples matched independent checksums and both Rust builds reported identical native steps with zero retries. The grouped-search regression now covers counts zero through 33 and an order-dependent wrapping accumulator. [Reproduction and input provenance](#pbmc68k-filter-and-barcode-lookup)

## Eight searches with a shared probe loop

Eight independent searches reuse the same checked batch loop, runtime key loads, and rank table. The selected lowering emits one body for the eight midpoint probes and loops over the guaranteed tree levels. The existing rank accounting handles an optional final probe. This keeps the code size independent of search depth in the main probe body. The differential test exercises query counts zero through 17 and an order-dependent suffix on unaligned data. The alias case still exercises transactional fallback.

In a matched pilot, fully unrolled eight lanes reduced PBMC68k lookup from 782.375 to 625.500 µs and PBMC3k lookup from 13.586 to 11.008 µs. Its timed PBMC68k region was 5,728 bytes. Four lanes used 2,800 bytes, and the selected shared loop used 2,140 bytes. The shared loop reduced both medians in its matched pilot, from 797.625 to 711.000 µs and from 14.203 to 12.508 µs. A tail-state variant saved another 72 bytes and had mixed timing medians. The selected version shares the probe body and uses the existing tail handling. The implementation adds 58 net Rust lines, and the release CLI grew by 160 bytes.

Warm median microseconds per complete pass on the Apple M3 Max. PBMC3k pools both full comparisons, with 36 measured groups of 64 passes per engine and workload. PBMC68k has 18 measured groups of four passes. Engine order was reversed in the second process of each comparison. All runs used the existing real inputs, Forth source, and shuffled query order. [PBMC3k first run](../benchmarks/standard/pbmc3k/eight-lane-pbmc3k-aarch64-macos.csv) · [PBMC3k recheck](../benchmarks/standard/pbmc3k/eight-lane-pbmc3k-recheck-aarch64-macos.csv) · [PBMC68k samples](../benchmarks/standard/pbmc3k/eight-lane-pbmc68k-aarch64-macos.csv)

| Engine | PBMC3k QC | PBMC3k lookup | PBMC68k QC | PBMC68k lookup |
| --- | ---: | ---: | ---: | ---: |
| Rust Cranelift, four lanes | 1.578 | 13.258 | 40.750 | 755.250 |
| Rust Cranelift, eight lanes | 1.570 | 12.539 | 40.000 | 672.625 |
| ccforth | 1.734 | 50.242 | 41.750 | 1,679.125 |
| SBCL Lisp-Forth | 7.969 | 154.594 | 196.000 | 8,171.750 |
| Gforth fast | 14.234 | 255.273 | 352.500 | 10,801.125 |
| pForth | 277.727 | 1,865.773 | 7,029.125 | 65,233.125 |
| Rust interpreter | 632.625 | 4,506.469 | 15,802.125 | 157,063.625 |

The eight-lane loop reduced lookup time by 5.4% on PBMC3k and 10.9% on PBMC68k. One process in the first PBMC3k run slowed down on both workloads, including its QC control. The first run's lookup medians were 13.609 and 14.914 µs in four-lane and eight-lane order. The recheck measured 13.219 and 12.453 µs, with matching 1.563 µs QC medians. All 756 samples matched their independent checksums. Both JIT builds recorded identical logical step totals and zero retries. The pinned Forth 2012 inventory, Core, main, floating-point, and Extended-Character suites passed in both dispatch modes. [Reproduction and input provenance](#pbmc68k-filter-and-barcode-lookup)

## Four independent barcode searches

The existing counted-loop proof and rank table now feed four interleaved search lanes. Each lane loads its key from the runtime query array. If the last group has fewer than four queries, spare lanes load the last valid key and their stack results and logical step charges are discarded. The pure result suffix runs in guest order, so an accumulator can depend on earlier results. The strengthened differential test exercises counts zero through nine, an order-sensitive accumulator, unaligned data, and a partial-byte alias that requires a transactional retry.

The selected lowering adds 15 net Rust lines and keeps one compiled group size. On AArch64 the timed PBMC68k barcode region grew from 1,616 to 2,800 bytes. The release CLI stayed at 3,743,984 bytes. In a separate pilot, moving each load closer to its comparison yielded a 2,764-byte region and mixed timing medians across the two datasets. The retained four-lane version emits the independent loads first.

Warm median microseconds per complete pass on the Apple M3 Max. Each engine ran in two fresh processes with reversed order. Measured groups contained 64 passes on PBMC3k and four on PBMC68k. Both lane counts ran the same Forth source, data and query order. [PBMC3k samples](../benchmarks/standard/pbmc3k/four-lane-pbmc3k-aarch64-macos.csv) · [PBMC68k samples](../benchmarks/standard/pbmc3k/four-lane-pbmc68k-aarch64-macos.csv)

| Engine | PBMC3k QC | PBMC3k lookup | PBMC68k QC | PBMC68k lookup |
| --- | ---: | ---: | ---: | ---: |
| Rust Cranelift, two lanes | 1.656 | 17.461 | 41.625 | 1,002.000 |
| Rust Cranelift, four lanes | 1.656 | 14.648 | 42.750 | 824.750 |
| ccforth | 5.328 | 59.664 | 43.500 | 1,798.250 |
| SBCL Lisp-Forth | 8.625 | 181.477 | 205.250 | 8,542.000 |
| Gforth fast | 14.898 | 294.531 | 369.375 | 11,519.250 |
| pForth | 307.195 | 1,996.211 | 7,466.875 | 69,754.625 |
| Rust interpreter | 755.148 | 5,299.922 | 17,085.000 | 172,287.625 |

Four lanes reduced lookup time by 16.1% on PBMC3k and 17.7% on PBMC68k. The four-lane lookup median absolute deviations were 0.594 and 22.750 µs. ccforth's PBMC3k QC median varied across comparisons and was 1.719 µs in the focused pilot. All 504 main-run samples matched their independent checksums. Both Rust builds reported identical native step totals and zero retries for both datasets. The four-lane release passed the pinned Forth 2012 inventory, Core, main, floating-point, and Extended-Character checks with both dispatch modes. [Reproduction and input provenance](#pbmc68k-filter-and-barcode-lookup)

## Paired independent barcode searches

The JIT recognizes a counted loop whose index selects a query, whose table and literal search width are invariant, and whose suffix only changes the Forth data stack. Both lanes use the existing midpoint proof and one rank-accounting table. The lowering emits both pivot loads before the comparisons at each guaranteed level, and the AArch64 disassembly shows the two load chains interleaved. The suffix still runs in guest order. An odd final group reuses the last valid query address in the spare lane and discards that lane's logical result and steps.

Both read spans are checked against guest memory and the fixed cell that holds the current query key. When either span overlaps that cell, the region retries transactionally so later reads can see the original writes. When the spans are disjoint, only the last key write is observable and the generated loop commits it at exit. The step-budget guard bounds the whole counted loop and telemetry charges the exact steps from the two guest searches. The dedicated regression covers empty, even, and odd loops, unaligned data, and a partial-byte alias. The source of the two Forth kernels and the shuffled query order are used as before.

The proof, lowering, and shared probe refactor add 345 net Rust lines. In the matched disassembly capture, the timed PBMC68k region grew from 1,020 to 1,616 bytes. The release CLI grew by 32.9 KiB, or 0.91%.

Warm median microseconds per complete pass on the Apple M3 Max. Each engine used two fresh processes with reversed order. Measured groups contained 64 passes on PBMC3k and four on PBMC68k. [PBMC3k samples](../benchmarks/standard/pbmc3k/paired-pbmc3k-aarch64-macos.csv) · [PBMC68k samples](../benchmarks/standard/pbmc3k/paired-pbmc68k-aarch64-macos.csv)

| Engine | PBMC3k QC | PBMC3k lookup | PBMC68k QC | PBMC68k lookup |
| --- | ---: | ---: | ---: | ---: |
| Rust Cranelift before | 1.633 | 23.016 | 44.250 | 1,368.125 |
| Rust Cranelift paired | 1.625 | 16.711 | 42.500 | 1,008.500 |
| ccforth | 1.672 | 51.313 | 42.250 | 1,765.750 |
| SBCL Lisp-Forth | 8.148 | 158.992 | 213.000 | 8,974.500 |
| Gforth fast | 15.016 | 274.039 | 383.125 | 11,913.750 |
| pForth | 288.148 | 1,932.875 | 7,432.625 | 70,275.750 |
| Rust interpreter | 650.281 | 4,654.023 | 16,809.375 | 170,258.375 |

The paired path reduced lookup time by 27.4% on PBMC3k and 26.3% on PBMC68k. On PBMC68k it took 42.9% less time than ccforth. The paired Rust median absolute deviation on that dataset was 18.250 µs. All 504 samples matched the independent checksums. The JIT builds reported identical native step totals and zero retries for each dataset. The pinned inventory and Core, main, floating-point, and Extended-Character checks passed in both dispatch modes. [Reproduction and input provenance](#pbmc68k-filter-and-barcode-lookup)

## Overlapped probes for shuffled barcode lookup

The PBMC68k JIT executes 16 guaranteed probes with conditional selects. Its optional final probe is the input-dependent branch in the search. Both query orders execute 1,097,264 guaranteed loads, 6,088 optional loads, 68,579 query loads, and 68,579 rank-accounting reads per pass. Replaying those addresses through a warm 128 KiB, eight-way LRU cache model with 128-byte lines gave 280,085 misses for shuffled queries and 9,108 for sorted queries. Of the excess misses, 82% were in the guaranteed probes and 18% in the accounting table. Across 128–256 KiB model capacities, 64–128 byte lines, and both set and full associativity, the excess ranged from about 156,000 to 272,000 misses. The warm model excludes prefetching and speculative execution. A two-bit predictor for the optional branch estimated 6,598 misses for shuffled queries and 9,132 for sorted queries. Instruments recorded the process, but the trace exported an empty hardware-event list. These modeled event counts leave the division of elapsed time unmeasured. [Apple CPU bottleneck guide](https://developer.apple.com/documentation/xcode/addressing-cpu-bottlenecks)

A control build removed the optional branch by selecting a safe address on every query and masking the extra comparison when the original search would skip it. The lookup gap was 841 µs with the branch and 859 µs with the control. The control adds a load and a dependency, so its timing measures the whole change. Cache locality is the stronger explanation given the address replay and the persistent timing gap in the branchless control. [Shuffled control samples](../benchmarks/standard/pbmc3k/lookahead-control-shuffled-aarch64-macos.csv) · [Sorted control samples](../benchmarks/standard/pbmc3k/lookahead-control-sorted-aarch64-macos.csv)

At two nonadjacent levels in a wide, guarded literal-width search, the JIT now issues both candidate child loads so that one memory access can overlap the preceding probe. Both addresses are in the existing checked span. The original comparison still selects the next child and only the selected record advances the search. This costs at most two extra physical loads per query and uses the same logical step and stack-depth accounting. The choice of levels depends on interval width. The change adds 21 net lines to interval lowering and 48 bytes to the timed PBMC68k AArch64 region, from 968 to 1,016 bytes. The benchmark uses the established query permutation for both PBMC datasets.

Warm median microseconds per complete pass on the Apple M3 Max. The engine order was reversed for the second process per engine. Groups contained 64 passes on PBMC3k and four on PBMC68k. [PBMC3k samples](../benchmarks/standard/pbmc3k/lookahead-pbmc3k-aarch64-macos.csv) · [PBMC68k samples](../benchmarks/standard/pbmc3k/lookahead-pbmc68k-aarch64-macos.csv)

| Engine | PBMC3k QC | PBMC3k lookup | PBMC68k QC | PBMC68k lookup |
| --- | ---: | ---: | ---: | ---: |
| Rust Cranelift before | 1.633 | 23.758 | 42.375 | 1,464.250 |
| Rust Cranelift tuned | 1.641 | 22.891 | 42.250 | 1,374.250 |
| ccforth | 1.750 | 51.555 | 42.500 | 1,764.250 |
| SBCL Lisp-Forth | 8.055 | 159.375 | 202.875 | 8,496.500 |
| Gforth fast | 14.539 | 266.203 | 371.125 | 11,419.625 |
| pForth | 287.625 | 1,918.695 | 7,295.875 | 68,617.750 |
| Rust interpreter | 648.297 | 4,700.188 | 16,776.750 | 165,872.250 |

PBMC68k lookup took 6.1% less time than the previous JIT and 22.1% less than ccforth in the matched run. The respective lookup median absolute deviations were 34.250 µs for tuned Rust, 11.000 µs for the previous JIT, and 13.500 µs for ccforth. PBMC3k is below the width threshold, and its median difference was smaller than the previous JIT's 1.094 µs median absolute deviation. All 504 samples passed checksum verification. Both Rust binaries reported identical native step totals and zero retries for each dataset. The pinned Forth 2012 inventory and Core, main, floating-point, and Extended-Character suites passed in both modes. [Reproduction and input provenance](#pbmc68k-filter-and-barcode-lookup)

## Fixed-displacement barcode probes

The AArch64 PBMC68k barcode trial used 16 guaranteed dependent loads and an optional final load. Each comparison selected the next pivot, and the indexed loads usually needed one or two additions before they could issue. The ccforth binary used an eight-instruction probe loop with the same load dependency. In a separate diagnostic, issuing all PBMC68k queries in sorted order reduced the tuned JIT median from 1.396 ms in the main run to 0.594 ms. This exposes sensitivity to query order, which affects probe locality and branch predictability. The headline benchmark uses the established shuffled query order. [Sorted-query diagnostic samples](../benchmarks/standard/pbmc3k/cursor-pbmc68k-sorted-profile-aarch64-macos.csv)

For guarded literal widths, the JIT now carries a byte pointer biased by the extra leaf when the level's minimum leaf count is even. That makes the pivot a fixed displacement from the pointer at every known level. A paired select with an unchanged half becomes a single select, and the rank-accounting byte is loaded directly into a full-width cell. The 16 guaranteed probes fell from 121 to 111 AArch64 instructions. The full timed barcode region shrank from 996 to 968 bytes. The change adds 28 net lines to the interval lowering and uses the existing range proof and metadata table. The code visits the same pivots in order, including for unsorted and unaligned input, and reports the same logical steps and stack peak.

Warm median microseconds per complete pass on the Apple M3 Max. Each engine ran in two fresh processes with reversed order, using 64 passes per measured group on PBMC3k and four on PBMC68k. The same Forth source and real inputs were used throughout. [PBMC3k samples](../benchmarks/standard/pbmc3k/cursor-pbmc3k-aarch64-macos.csv) · [PBMC68k samples](../benchmarks/standard/pbmc3k/cursor-pbmc68k-aarch64-macos.csv)

| Engine | PBMC3k QC | PBMC3k lookup | PBMC68k QC | PBMC68k lookup |
| --- | ---: | ---: | ---: | ---: |
| Rust Cranelift before | 1.563 | 25.594 | 40.125 | 1,596.250 |
| Rust Cranelift tuned | 1.570 | 21.695 | 40.000 | 1,395.500 |
| ccforth | 2.266 | 52.773 | 41.625 | 1,712.625 |
| SBCL Lisp-Forth | 7.836 | 153.055 | 196.375 | 8,157.250 |
| Gforth fast | 14.266 | 262.336 | 353.875 | 10,820.250 |
| pForth | 276.656 | 1,845.609 | 7,079.625 | 65,042.250 |
| Rust interpreter | 625.344 | 4,447.109 | 15,852.875 | 156,322.625 |

Lookup took 15.2% less time on PBMC3k and 12.6% less on PBMC68k than the previous Rust build. On PBMC68k, the lookup lead over ccforth widened from 6.8% to 18.5% in the matched rerun. The tuned Rust and ccforth lookup median absolute deviations there were 6.875 and 30.375 µs. All 504 full-run samples matched their independent checksums. Both Rust builds recorded the same native step totals for each dataset and zero retries. The final release passed the pinned Forth 2012 inventory, Core, main, floating-point, and Extended-Character checks with both dispatch modes. [Reproduction and input provenance](#pbmc68k-filter-and-barcode-lookup)

## PBMC68k filter and barcode lookup

The checked binary search now uses one byte per possible terminal rank for up to 128 KiB per compiled region. A balanced midpoint tree has a guaranteed probe count of `floor(log2(width + 1))` followed by at most one more probe. For a guarded literal width the JIT emits the guaranteed probes without loop backedges. Each tier carries the lower bound and one bit for the extra terminal rank in its interval. The final rank indexes the compiler-owned byte containing the exact right-turn count and the extra-probe bit. Every probe still reads the runtime array in the original order, and the reconstructed Forth step count and peak stack depth agree with interpretation. Widths outside the specialization use the existing checked paths.

The official 10x Genomics filtered Donor A count matrix contains 68,579 barcodes, 32,738 genes and 37,323,295 count entries. The same PBMC3k metrics script computed detected genes, total UMIs, and mitochondrial UMIs. An independent streaming calculation reproduced every row. The original 5% and 10% mitochondrial thresholds retained 68,260 and 68,507 barcodes respectively. The runner now packs the ranked GEM group into the key to prevent 2,701 duplicate keys from repeated nucleotide sequences across groups. PBMC3k retains its original encoding, and both benchmarks use the same Forth kernel file. [Official dataset and license](https://www.10xgenomics.com/datasets/fresh-68-k-pbm-cs-donor-a-1-standard-1-1-0) · [Shared Forth kernels](../benchmarks/standard/pbmc3k/kernels.fs)

Warm median microseconds per complete pass over 68,579 records on the Apple M3 Max. There are 18 measured groups per engine and workload, with four passes per group to stay within the native region step budget. Engine order was reversed for the second fresh process. [Raw samples](../benchmarks/standard/pbmc3k/pbmc68k-aarch64-macos.csv)

| Engine | QC filter | Barcode lookup |
| --- | ---: | ---: |
| Rust Cranelift before | 40.000 | 2,406.750 |
| Rust Cranelift tuned | 41.000 | 1,604.125 |
| ccforth | 53.625 | 1,676.375 |
| SBCL Lisp-Forth | 208.875 | 8,329.750 |
| Gforth fast | 360.125 | 10,790.625 |
| pForth | 7,031.500 | 65,031.500 |
| Rust interpreter | 15,991.000 | 157,453.125 |

The JIT reduced lookup time by 33.3% against its prior release and took 4.3% less time than ccforth. Lookup median absolute deviations were 13.1 µs for tuned Rust and 12.1 µs for ccforth. The QC kernel and lowering were unchanged. Because its ccforth median absolute deviation was 10.5 µs in the main run, a separate QC-only comparison used 32 passes per sample and six processes per build. It measured 41.141 µs for tuned Rust and 45.000 µs for ccforth, with respective median absolute deviations of 0.813 and 3.469 µs. A PBMC3k recheck retained the original checksums, reduced the tuned Rust lookup from 48.133 to 25.516 µs, and measured 1.563 µs for QC in both Rust releases. [QC recheck samples](../benchmarks/standard/pbmc3k/pbmc68k-qc-recheck-aarch64-macos.csv) · [PBMC3k recheck samples](../benchmarks/standard/pbmc3k/wide-search-pbmc3k-aarch64-macos.csv)

All 252 main-run samples matched independent per-pass checksums of `7038159675` for QC and `80671955902787` for lookup. Both Rust builds compiled the two timed groups, recorded exactly 2,669,109,615 logical native steps in each process, and had zero retries. The release passed the pinned Forth 2012 inventory, Core, main, floating-point, and Extended-Character checks in both dispatch modes.

Download the official filtered gene-barcode matrices into the work directory, extract them there, and set the comparator variables in [Reproduce](#reproduce). The source archive's SHA-256 is `3f35f37ff344bc9b32f97cd003ac986ebb9b5d7f31006c53dff4cb38da267931`. The generated TSV's SHA-256 is `1e89f25f79858e5b927c4d42246618f26975e09874aaf13a864bdf4f3005dabc`.

```sh
work=examples/single-cell-qc/work/pbmc68k
mkdir -p "$work"
curl -fL -o "$work/filtered.tar.gz" \
  https://cf.10xgenomics.com/samples/cell-exp/1.1.0/fresh_68k_pbmc_donor_a/fresh_68k_pbmc_donor_a_filtered_gene_bc_matrices.tar.gz
tar -xzf "$work/filtered.tar.gz" -C "$work"
Rscript examples/single-cell-qc/metrics.R "$work/filtered_matrices_mex/hg19" "$work/metrics.tsv"
cargo build --release --locked -p forthr --features jit
RUST_NATIVE_BATCH=1 RUST_JIT_BASELINE=/path/to/previous/forth \
  ruby benchmarks/standard/pbmc3k/run.rb "$work/metrics.tsv" \
    target/release/forth /path/to/pbmc68k-results.csv 4 9
```

## PBMC3k predicate mask tuning

The four-row QC loop combined two single-bit predicate results in a narrow register and extended them before the weighted sum. A local Cranelift rewrite now recognizes two distinct bits produced by widened comparisons. It selects the higher bit and conditionally sets the lower bit in the same cell. The rule depends only on the two comparison instructions and their bit positions. Both benchmark runs use the same PBMC3k kernels and input file.

The AArch64 loop fell from 69 to 66 instructions per four rows. The conditional selects reuse a shared constant across rows, removing all four byte extensions in the continuing loop. The batch disassembly already hoisted the span guard outside the repeated scans. An isolated A/B measured 1.859 µs before and 1.641 µs after among 256 checksum-verified samples per build, with identical logical steps and zero native retries.

Warm median microseconds per complete pass over 2,700 barcodes on the Apple M3 Max. The full comparison used the previous release as the matched Rust baseline. [Native batch samples](../benchmarks/standard/pbmc3k/predicate-native-batch-aarch64-macos.csv) · [Per-pass samples](../benchmarks/standard/pbmc3k/predicate-per-pass-aarch64-macos.csv)

| Engine | Native-batch QC | Native-batch lookup | Per-pass QC | Per-pass lookup |
| --- | ---: | ---: | ---: | ---: |
| Rust Cranelift before | 1.875 | 51.484 | 1.914 | 51.430 |
| Rust Cranelift tuned | 1.734 | 54.563 | 1.703 | 52.305 |
| ccforth | 1.891 | 61.406 | 1.984 | 59.031 |
| SBCL Lisp-Forth | 8.633 | 168.789 | 8.578 | 158.930 |
| Gforth fast | 14.891 | 294.063 | 15.438 | 283.359 |
| pForth | 322.219 | 2,141.500 | 300.414 | 1,996.445 |
| Rust interpreter | 683.836 | 4,992.781 | 668.734 | 4,894.594 |

The tuned QC median was lower than ccforth's in both modes. In a separate QC-only recheck, the previous Rust, tuned Rust, and ccforth medians were 1.867, 1.641, and 1.670 µs. That check interleaved six processes per engine and measured 15 groups of 512 passes per process. The 0.029 µs difference between tuned Rust and ccforth was smaller than ccforth's 0.037 µs median absolute deviation. Lookup's measured change between Rust builds was within the tuned Rust samples' dispersion in both full runs. [QC recheck samples](../benchmarks/standard/pbmc3k/predicate-qc-recheck-aarch64-macos.csv)

All 504 samples in the full comparisons matched their independent checksums. The tuned and baseline Rust runs recorded identical logical steps within each configuration and zero native retries. The final release passed the pinned Forth 2012 inventory and suite with both dispatch modes. [Runner and reproduction](#pbmc3k-affine-scan-tuning)

## PBMC3k grouped scans and lookup accounting

The filter's checked scan now groups four rows when the compiler proves that its only changed stack slot is a wrapping sum of independent terms. The four partial sums expose parallel arithmetic and allow paired loads across adjacent rows. The existing span check covers every field, the scalar tail handles any remaining rows, and the compiler reports the original instruction count and stack depth. A narrow predicate representation lets Cranelift combine condition bits before widening them to a Forth cell.

The barcode search uses a small immutable probe-accounting table when the compiler finds a bounded literal width and the runtime width matches. Exactly one path in the midpoint tree leads to each final rank, even if the input values are unsorted. The table records the depth and right-turn count for that path. It contains one byte per possible rank and takes at most 4 KiB per compiled region. The original probes still load runtime keys. The final rank supplies the exact logical accounting after the last probe.

Four-row scalar grouping took 1.91 µs in a filter pilot, versus 2.41 µs for an exact SIMD prototype using packed rows and byte shuffles. Groups of two or eight and a pointer-based loop test gave similar or slower results. Lookup experiments with tagged bounds and shift-based decision histories increased time. The bounded rank table moved accounting out of the probe loop and retained the better timing.

Warm median microseconds per complete pass over 2,700 barcodes on the Apple M3 Max. The table uses the same kernels, data, and timing driver as the affine-scan comparison. [Raw samples](../benchmarks/standard/pbmc3k/grouped-rank-aarch64-macos.csv)

| Engine | QC filter | Barcode lookup |
| --- | ---: | ---: |
| Rust Cranelift before | 2.172 | 59.563 |
| Rust Cranelift tuned | 1.883 | 49.250 |
| ccforth | 1.688 | 52.148 |
| SBCL Lisp-Forth | 7.930 | 170.992 |
| Gforth fast | 14.398 | 264.039 |
| pForth | 288.125 | 1,893.156 |
| Rust interpreter | 637.078 | 4,610.117 |

Rust took 13% less filter time than its baseline and reduced the absolute gap to ccforth by 60%. ccforth led the filter by 0.195 µs per pass. Rust took 17% less time on lookup than its baseline and 5.6% less than ccforth. The tuned and baseline JIT processes reported the same logical steps with zero native retries. All 252 samples matched independent checksums. The release passed the pinned Forth 2012 suite in both dispatch modes. [Runner and reproduction](#pbmc3k-affine-scan-tuning)

The runner also accepts `RUST_NATIVE_BATCH=1` to compile an entire measurement group of 64 passes as one Rust region. This keeps the kernels and inputs identical and measures a batch with one interpreter dispatch. In the separate full comparison, the Rust and ccforth QC medians were 1.813 and 1.773 µs per pass. The corresponding lookup medians were 49.391 and 51.750 µs. Both Rust releases ran the full timed groups natively with identical logical steps and zero retries. All 252 samples matched their checksums. [Native batch samples](../benchmarks/standard/pbmc3k/native-batch-aarch64-macos.csv)

## PBMC3k affine scan tuning

Disassembly of the actual AArch64 executables showed a 16-instruction scalar loop in ccforth. Clang paired the gene-count and total-UMI loads with `LDP`, advanced a row pointer by 24 bytes, combined the signed gene bounds into one unsigned range check, and accumulated the weighted result with `MADD`. The generated C uses native addresses and carries no Forth instruction budget. The previous Cranelift loop recomputed the row offset, tested bounds before each of its three loads, tested the step budget at each backedge, and materialized full-width Forth flags before masking them. Clang's vectorizer reported that vectorizing this loop was unprofitable. [LLVM loop vectorizer](https://llvm.org/docs/Vectorizers.html#the-loop-vectorizer)

The JIT now recognizes a straight-line counted read-only scan when the address expressions prove a common positive stride and invariant base. It checks the full span and exact logical step budget before entering the loop. It advances a pointer, pairs adjacent cell loads, carries compare predicates into masked values and fuses signed constant bounds. It also factors literal wrapping multipliers with two set bits to expose shared products. The proof uses compiled operations and current runtime bounds. Reads still depend on the actual input bytes, and unproven loops keep the general native path. An input that fails the checked scan guard retries in the interpreter.

The continuing Rust QC path dropped from 55 to 24 AArch64 instructions per row. The remaining extra instructions include extending condition values, shifting one comparison operand, and copying the next index on the backedge. The generated barcode lookup region was byte-identical in the two profile builds.

Warm median microseconds per complete pass over 2,700 barcodes on the Apple M3 Max. The before and after Rust releases were measured in the same run. [Raw samples](../benchmarks/standard/pbmc3k/affine-scan-aarch64-macos.csv)

| Engine | QC filter | Barcode lookup |
| --- | ---: | ---: |
| Rust Cranelift before | 4.625 | 61.258 |
| Rust Cranelift tuned | 2.258 | 60.836 |
| ccforth | 1.672 | 51.977 |
| SBCL Lisp-Forth | 8.305 | 158.078 |
| Gforth fast | 14.789 | 266.688 |
| pForth | 290.008 | 1,949.219 |
| Rust interpreter | 645.305 | 4,653.875 |

The Rust QC filter ran 2.05× faster and took 35% longer than ccforth in this run. Barcode timing stayed within the Rust runs' observed variation. The original and tuned binaries recorded the same logical steps and zero native retries on the measured data. All 252 samples matched the independent checksums. The tuned release passed the pinned Forth 2012 inventory and conformance suites with both dispatch modes.

The two PBMC3k kernels and their data preparation are the same as in the [original run](#pbmc3k-filter-and-barcode-lookup). Use the same comparator environment and pass the previous release executable as `RUST_JIT_BASELINE` to include it in the matched measurement.

```sh
RUST_JIT_BASELINE=/path/to/previous/forth ruby benchmarks/standard/pbmc3k/run.rb \
  examples/single-cell-qc/work/metrics.tsv target/release/forth /path/to/pbmc3k-results.csv
```

## PBMC3k filter and barcode lookup

Warm median microseconds per complete pass over 2,700 records on the Apple M3 Max. The filter evaluates both QC policies. The lookup pass searches once for each of the 2,700 existing barcodes in a deterministic shuffled order. [Raw samples](../benchmarks/standard/pbmc3k/aarch64-macos.csv)

| Engine | QC filter | Barcode lookup |
| --- | ---: | ---: |
| ccforth | 2.555 | 56.078 |
| Rust Cranelift JIT | 4.469 | 58.813 |
| SBCL Lisp-Forth | 7.875 | 159.227 |
| Gforth fast | 14.906 | 261.109 |
| pForth | 276.055 | 1,861.445 |
| Rust interpreter | 642.344 | 4,554.156 |

The Rust JIT took 1.75× as long as ccforth on the filter and about 5% longer on lookup. The lookup medians differed by 2.73 µs per pass. The median absolute deviations were 0.86 µs for Rust and 6.34 µs for ccforth, so the lookup gap is small relative to the observed variation. The measured lookup keeps the original 2,700 keys and therefore uses a non-power-of-two initial range.

The source is the public 10x Genomics PBMC3k filtered gene-barcode matrix. The archive matched SHA-256 `847d6ebd9a1ec9a768f2be7e40ca42cbfe75ebeb6d76a4c24167041699dc28b5`. Fresh extraction regenerated the demo's metrics TSV byte for byte, with SHA-256 `f79e5ac2e315b91dc86e8bf0d7a23170a8796eaffcf08beb48669a5e9ec672f6`. The two QC policies kept 2,638 and 2,689 barcodes and differed on 51. [10x Genomics dataset and license](https://www.10xgenomics.com/datasets/3-k-pbm-cs-from-a-healthy-donor-1-standard-1-0-0) · [QC demo and derivation](../examples/single-cell-qc/README.md)

Every engine loads the same little-endian input file at runtime and runs the same Forth kernels. The QC kernel loads three measurements per cell, tests the strict 200–2,500 gene band and 5% and 10% mitochondrial cutoffs, and weights the verdict by its original row index. The search kernel reads 28-bit, order-preserving encodings of the 14 nucleotide bases. All barcodes share the `-1` suffix. It binary-searches the sorted keys for each existing query and accumulates an order-sensitive checksum of the ranks. The Forth drivers also edit a gene count and a query key during warm-up and check for the expected changes before restoring the original inputs. [Shared Forth kernels](../benchmarks/standard/pbmc3k/kernels.fs)

Each engine ran in two fresh processes with the engine order reversed on the second run. Each process used four untimed warm-up groups and nine measured groups per workload. A group repeats a full pass 64 times. Timing starts after loading data and compiling the kernels. Rust, Gforth and ccforth use in-process `UTIME`, SBCL uses its real-time clock and pForth uses flushed markers and an external monotonic clock. All 216 samples matched the independently computed checksums of `10812805` for QC and `4897365459` for lookup per pass. The Rust JIT ran both kernels natively with zero retries. The comparator versions and Clang flags are listed under [Method](#method).

After generating the demo's `metrics.tsv`, build the CLI and set the comparator paths documented in [Reproduce](#reproduce). This command runs both Rust modes and all four external engines.

```sh
cargo build --release --locked -p forthr --features jit
ruby benchmarks/standard/pbmc3k/run.rb \
  examples/single-cell-qc/work/metrics.tsv target/release/forth /path/to/pbmc3k-results.csv
```

## Closed-form filter and checked lookup

Warm median milliseconds on the Apple M3 Max. Both Rust binaries used Cranelift. The baseline is the tuned release from the preceding comparison. [Raw samples](../benchmarks/standard/jit-loop-optimization-aarch64-macos.csv)

| Workload | Rust JIT before | Rust JIT after | ccforth | SBCL Lisp-Forth | Gforth fast | pForth |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Call-heavy filter | 0.422711 | 0.000203 | 0.121313 | 0.293719 | 2.126828 | 17.592563 |
| FNV-1a | 2.098 | 2.087 | 2.935 | 2.246 | 3.088 | 50.577 |
| CRC-32 | 4.255 | 4.252 | 4.367 | 15.433 | 22.514 | 99.399 |
| Binary lower bound | 7.246 | 2.110 | 2.878 | 15.441 | 27.034 | 199.412 |

The filter's score is a unit countdown with an invariant cutoff and a constant contribution from each side of the comparison. The JIT proves that shape from the compiled Forth operations and calculates each branch count over the range. The resulting workload took about 0.20 µs per original batch, around 600× faster than ccforth in this run. The measured speedup applies to this synthetic workload and its provable loop shape.

The search proof checks the initial span once and preserves the probe order, even for unsorted data. For a power-of-two width, the native loop halves a stride and updates a single cursor. The final cursor encodes right turns, so the JIT can reconstruct Forth's logical steps and stack peak outside the probe loop. Lookup ran 3.43× faster than the former Rust JIT and took 27% less time than ccforth. FNV-1a and CRC-32 timings were nearly unchanged between Rust builds.

The filter inputs and Forth kernel are unchanged. Each timed sample repeats the original 64-invocation batch 64 times and reports elapsed time per original batch because the tuned JIT approached the timer's resolution. The CSV retains elapsed microseconds, aggregate checksum, and number of batches. SBCL repeats the same Forth batch in its Lisp driver. The Rust wrapper preserves separate native invocations under the per-region step cap. Every one of the 282 samples matched its independent checksum. Both Rust binaries confirmed the same logical execution totals and zero native retries on the measured programs.

```sh
FORTH_FILTER_BATCHES=64 ruby benchmarks/standard/run.rb --compare-jit \
  /path/to/before/release/forth /path/to/after/release/forth /path/to/results.csv
```

Use the comparator environment variables in [Reproduce](#reproduce). The optimized release passed the pinned 435-name Forth 2012 inventory and committee conformance checks in both dispatch modes. [Verification command](FORTH2012.md#verification)

## Previous generated-code profile

I disassembled the previous JIT's actual emitted AArch64 code and the ccforth executables built with the benchmark's Clang flags. The workload sources and setup were the same. These are observations about generated instructions, with timings measured separately below.

| Hot loop | Rust JIT before | ccforth |
| --- | --- | --- |
| Filter | Scalar loop. A comparison could go through `CSET`, `AND`, `CMP`, `CSETM`, and `CBZ` when the Forth flag fed a branch. | Four NEON accumulators process eight scores per iteration and reduce at the end. |
| CRC-32 | Thirty-two expanded bit rounds with a `TBZ` on each bit and split bookkeeping on both paths. | Thirty-two scalar bit rounds use shift, XOR, test and conditional select. The record loop keeps its backedge. |
| Binary lookup | Reloaded the fixed table base during each probe and made guarded accesses. The two midpoint updates were split by a branch. | Hoisted the table base, forwarded the query key in a register, and selected the midpoint update. Its indexed load uses a native unchecked address. |

That tuning passes comparisons directly to branches when possible, converts small pure branches to selects, and records observed stack depths with a bitset. Fixed guest addresses can be guarded once and their values forwarded through SSA. Stores write through so dynamic aliases see the new value, and partially overlapping fixed cells are excluded from forwarding. Before the loop optimizations above, the Rust filter used a scalar loop. [LLVM loop vectorization](https://llvm.org/docs/Vectorizers.html#the-loop-vectorizer)

A separate ccforth filter experiment compiled the same generated C twice without LTO and added `-fno-vectorize -fno-slp-vectorize` to the second build. Disassembly confirmed that the NEON comparisons disappeared. The warm median increased from 0.189 to 0.230 ms across 18 checksum-verified samples per build. Vectorization accounts for part of the lead, and the scalar ccforth build still took less time than the tuned Rust JIT in the main comparison.

## Tuned Cranelift results

Both Rust builds have Cranelift enabled. Warm medians are in milliseconds on the Apple M3 Max. The filter row measures 64 invocations. The two Rust releases were rebuilt with Rust 1.99.0 in separate target directories and measured in before–after–after–before order. [Raw samples](../benchmarks/standard/jit-optimized-aarch64-macos.csv)

| Workload | Rust JIT before | Rust JIT tuned | Speedup | SBCL Lisp-Forth | Gforth fast | pForth | ccforth |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Call-heavy filter | 0.577 | 0.420 | 1.37× | 0.302 | 2.121 | 17.677 | 0.184 |
| FNV-1a | 2.234 | 2.225 | 1.00× | 2.224 | 3.230 | 51.159 | 2.945 |
| CRC-32 | 11.275 | 4.547 | 2.48× | 15.503 | 22.498 | 100.858 | 4.204 |
| Binary lower bound | 11.629 | 7.347 | 1.58× | 15.486 | 27.350 | 202.020 | 2.956 |

CRC-32 took 8.2% longer than ccforth. The filter and lookup took 2.28× and 2.49× as long, respectively. Tuned Rust median absolute deviations were 0.000, 0.0025, 0.008, and 0.040 ms in table order, at the reported timer precision. Every sample matched its independent checksum. Both repetitions of each Rust build compiled the named hot regions and recorded zero native retries. The tuned release passed the pinned conformance runner in both dispatch modes. The SBCL comparator used the working snapshot identified below.

Build the previous and tuned sources separately with `cargo build --release --locked -p forthr --features jit`. Supply the comparator environment variables in [Reproduce](#reproduce) and pass the corresponding binaries.

```sh
ruby benchmarks/standard/run.rb --compare-jit \
  /path/to/before/release/forth /path/to/tuned/release/forth /path/to/results.csv
```

## Initial Cranelift results

Median warm milliseconds from the same Rust release executable with and without `--jit`. The filter row measures 64 invocations. [Raw JIT comparison samples](../benchmarks/standard/jit-aarch64-macos.csv)

| Workload | Rust interpreter | Rust Cranelift | Speedup | SBCL Lisp-Forth | Gforth fast | pForth | ccforth |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Call-heavy filter | 31.058 | 0.578 | 53.7× | 0.306 | 2.142 | 17.762 | 0.165 |
| FNV-1a | 95.909 | 2.267 | 42.3× | 2.249 | 3.275 | 50.917 | 2.642 |
| CRC-32 | 179.886 | 10.600 | 17.0× | 15.538 | 23.225 | 100.780 | 4.061 |
| Binary lower bound | 472.985 | 11.257 | 42.0× | 15.467 | 29.974 | 202.727 | 2.958 |

The JIT took about 9 µs per filter invocation. It ran faster than Gforth and pForth on all four workloads, and faster than SBCL on two. FNV-1a was within 1% of SBCL and within the observed dispersion. Compared with ccforth, the JIT took 3.50× as long on the filter, 2.61× as long on CRC-32 and 3.81× as long on lookup. FNV-1a took about 14% less time in this run.

Every one of the 282 samples matched the independent checksum. Both JIT repetitions confirmed native execution of `FILTER-BATCH`, `FINGERPRINT-WORKLOAD`, `CRC-WORKLOAD`, and `INDEX-WORKLOAD`, with zero native retries. Warm-up includes first-use native compilation and is excluded from these timings. The published Forth 2012 inventory, committee suites and Extended-Character checks passed with JIT enabled. [Compiler and fallback contract](FORTH2012.md#cranelift-jit)

The SBCL comparator used the previously measured working Lisp-Forth snapshot and byte-identical workload sources. The sibling checkout at the time of the run reported `Unknown word CHAR` during initialization. The snapshot's `compiler.lisp` SHA-256 was `cba9f3ab5b93bf60d7f7bdf7f50572898cac03ec00e4d425a5eb79c7cb48b982`.

To reproduce the JIT comparison, use the comparator environment variables below and pass the same release binary as both Rust arguments. The runner checks native word names and retries before accepting samples.

```sh
cargo build --release --locked -p forthr --features jit
ruby benchmarks/standard/run.rb --jit target/release/forth target/release/forth /path/to/jit-results.csv
```

## Interpreter release optimization

The earlier comparison measured the interpreter release profile change. The filter row is a batch of 64 invocations. [Raw interpreter samples](../benchmarks/standard/aarch64-macos.csv)

| Workload | Rust before | Rust optimized | Speedup | SBCL Lisp-Forth | Gforth fast | pForth | ccforth |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Call-heavy filter | 59.087 | 32.645 | 1.81× | 0.339 | 2.450 | 18.584 | 0.110 |
| FNV-1a | 184.324 | 101.594 | 1.81× | 2.320 | 3.249 | 53.788 | 2.421 |
| CRC-32 | 275.799 | 187.923 | 1.47× | 16.461 | 23.500 | 105.876 | 4.189 |
| Binary lower bound | 851.481 | 498.064 | 1.71× | 14.680 | 28.960 | 213.725 | 3.128 |

The optimized Rust binary processes one filter invocation in about 510 µs. It remains about 1.8× slower than pForth on the filter and CRC-32, 1.9× slower on FNV-1a, and 2.3× slower on binary search. The native-code engines have a wider lead. The optimized Rust median absolute deviations were 0.346 ms, 1.814 ms, 1.101 ms, and 7.945 ms in table order.

## Optimization

The workspace release profile enables fat LTO and one codegen unit, matching Forthling's own standalone settings. Cargo takes profile settings from the workspace root and ignores them in dependencies. These settings apply to workspace release builds and increase optimization time during compilation. The measured CLI binary shrank from 1,924,512 to 1,483,312 bytes. [Cargo build profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)

AArch64 disassembly showed instruction clone dispatch and a general dispatch frame on compiled calls. A scratch fork tried borrowing instructions, separating common calls from deferred and other uncommon kinds, predecoding primitive calls, and storing compiled code in reference-counted slices. The short trials with the same LTO settings suggested roughly 4–16% additional savings in elapsed time across these programs. The interpreter measurements above use the release profile and the upstream runtime. System sampling failed to attach, so the hot-path observations come from disassembly and the comparison builds.

## Workloads

| Workload | Timed work | Expected checksum |
| --- | --- | ---: |
| [Call-heavy filter](../benchmarks/standard/filter.fs) | A batch of 64 queries at about 8,200 scores each, with a call to `WEIGHT` per score | 1047520 |
| FNV-1a | Fingerprint 262,144 64-bit records, with two record-word calls per loop iteration | 377621026472220549 |
| CRC-32 | Compute the bit-at-a-time checksum of 150,000 32-bit records with nested record, byte and bit words | 2220358034 |
| Binary lower bound | Run 250,000 searches of an 8,192-entry sorted record index | 1216060449 |

The applications use `benchmarks/real-kernels.fs` from the sibling Lisp-Forth project. Its `benchmarks/real-oracle.rb` independently computes the three application checksums. For filter invocation `i`, the expected sum is `n + 2 × (n − cutoff)`, with `n = 8192 + (i mod 32)` and `cutoff = 4096 + (i mod 64)`. The timed parts use ordinary Forth and the same input sizes across engines.

## Method

All timings are warm. Each process warms up the workload before measuring. Compilation, process startup, setup, and result printing are outside the timed region. Rust measured nine trials per workload in each of two fresh processes, in before–after–after–before order. The other engines measured nine trials per workload except for SBCL's three applications, which measured seven. The filter timings are for a batch of 64 invocations.

Rust and Gforth use in-process `UTIME`. SBCL reads its internal real-time clock. Stock pForth uses flushed markers with an external monotonic clock, which adds pipe and scheduling overhead. ccforth measures in process and uses a Clang barrier on inputs and outputs to keep the computation between timestamps. Every reported sample is checked against the expected integer checksum. Forthling and Lisp-Forth have checked virtual memory, and the other engines use their native address and execution models.

The host was an Apple M3 Max on arm64 macOS 15.5 (24F74) with Rust and Cargo 1.99.0, SBCL 2.6.9 and Gforth fast 1.0.2. pForth was v2.0.1 (`3956a7fd77845a04006973a7ba97a4b65d437e7e`). ccforth was `92b242f43cac97a4c527dd817706c500c52ed7a6`, and Clang 23.1.4 compiled its generated C with `-O3 -march=native -flto -fwrapv -fno-strict-aliasing`.

## Reproduce

The two builds use the same Rust source and locked dependencies. The environment overrides on the first build select the prior release settings. Supply the absolute path of the sibling Lisp-Forth checkout and the comparison binaries. The runner requires Ruby and Perl in addition to the engine toolchains.

```sh
CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  cargo build --release --locked -p forthr --target-dir target/standard-baseline
cargo build --release --locked -p forthr

LISP_FORTH=/path/to/lisp-forth GFORTH=/path/to/gforth-fast \
PFORTH=/path/to/pforth_standalone CCFORTH=/path/to/ccforth \
CLANG=/path/to/clang \
  ruby benchmarks/standard/run.rb \
  target/standard-baseline/release/forth target/release/forth /path/to/results.csv
```

The runner writes one row per sample and prints median elapsed milliseconds and median absolute deviation. The optimized binary passed the published dictionary inventory, Core, main, floating-point, and Extended-Character checks on this host. The release conformance command is in the [Forth 2012 manual](FORTH2012.md).
