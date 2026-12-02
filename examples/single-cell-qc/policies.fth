( Inputs are detected genes, total UMIs and mitochondrial UMIs. )
( Outputs are gene-band pass, mitochondrial pass and final keep. )
: gene-band? ( i64 -- bool )
  dup 200 > swap 2500 < and
;

: mitochondrial-below? ( i64 i64 i64 -- bool )
  rot * swap 100 * >
;

: qc-with-limit ( i64 i64 i64 i64 -- bool bool bool )
  mitochondrial-below?
  swap gene-band? swap over over and
;

: mt-limit ( -- i64 ) 5 ;
: baseline-qc ( i64 i64 i64 -- bool bool bool )
  mt-limit qc-with-limit
;

( Earlier calls continue to use the prior definition. )
: mt-limit ( -- i64 ) 10 ;
: candidate-qc ( i64 i64 i64 -- bool bool bool )
  mt-limit qc-with-limit
;
