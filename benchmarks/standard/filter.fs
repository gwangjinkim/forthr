\ Count weighted scores. Each score crosses the WEIGHT word boundary.
: weight over over < if rot 3 + rot rot else rot 1 + rot rot then ;
: filter 0 swap rot begin dup 0 > while weight 1 - repeat drop drop ;
: filter-batch ( repetitions -- checksum )
  0 swap 0 ?do i 31 and 8192 + i 63 and 4096 + filter + loop ;
