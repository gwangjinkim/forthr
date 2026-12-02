: filter ( count cutoff -- score )
  0 swap rot
  begin dup 0 > while
    over over < if rot 3 + rot rot else rot 1 + rot rot then
    1 -
  repeat
  drop drop
;

: filter-benchmark ( repetitions -- checksum )
  0 swap 0 ?do
    i 31 and 8192 + i 63 and 4096 + filter +
  loop
;

: filter-sample ( repetitions -- )
  utime 2>r
  filter-benchmark
  utime 2r> d- d. . cr
;
