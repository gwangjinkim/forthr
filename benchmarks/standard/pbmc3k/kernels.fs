\ PBMC3k records contain detected genes, total UMIs and mitochondrial UMIs.
: mt-bits ( total mito-x100 -- mask )
  2DUP SWAP 5 * < 1 AND -ROT SWAP 10 * < 2 AND OR ;

: qc-mask ( record -- mask )
  DUP @ DUP 200 > SWAP 2500 < AND
  SWAP DUP CELL+ @ SWAP 2 CELLS + @ 100 * mt-bits AND ;

: qc-scan ( records count -- checksum )
  0 SWAP 0 ?DO
    OVER I 3 * CELLS + qc-mask I 1+ * +
  LOOP NIP ;

VARIABLE pb-key-base
VARIABLE pb-query-base
VARIABLE pb-query-key

: barcode-midpoint ( lo hi -- mid ) OVER - 1 RSHIFT + ;

: barcode-step ( lo hi -- lo' hi' )
  2DUP barcode-midpoint DUP CELLS pb-key-base @ + @ pb-query-key @ <
  IF 1+ ROT DROP SWAP ELSE SWAP DROP THEN ;

: barcode-lower-bound ( key count -- rank )
  SWAP pb-query-key ! 0 SWAP
  BEGIN 2DUP < WHILE barcode-step REPEAT DROP ;

: barcode-lookups ( queries keys count -- checksum )
  SWAP pb-key-base ! SWAP pb-query-base !
  0 SWAP DUP 0 ?DO
    pb-query-base @ I CELLS + @ OVER barcode-lower-bound
    1+ I 1+ * ROT + SWAP
  LOOP DROP ;
