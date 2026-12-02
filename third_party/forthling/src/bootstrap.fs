\ These definitions require only the Rust seed and ordinary Forth compilation.
-1 CONSTANT TRUE   0 CONSTANT FALSE   32 CONSTANT BL
: NIP     SWAP DROP ;
: TUCK    SWAP OVER ;
: -ROT    ROT ROT ;
: ?DUP    DUP IF DUP THEN ;
: 2DUP    OVER OVER ;
: 2DROP   DROP DROP ;
: 2SWAP   ROT >R ROT R> ;
: 2OVER   3 PICK 3 PICK ;

: >       SWAP < ;
: INVERT  TRUE XOR ;
: 1+      1 + ;
: 1-      1 - ;
: 2*      1 LSHIFT ;
: 0=      0 = ;
: 0<      0 < ;
: 0>      0 > ;
: <>      = 0= ;
: NEGATE  0 SWAP - ;
: ABS     DUP 0< IF NEGATE THEN ;
: MIN     2DUP > IF SWAP THEN DROP ;
: MAX     2DUP < IF SWAP THEN DROP ;
: 2/      DUP 0< $8000000000000000 AND SWAP 1 RSHIFT OR ;

\ Double cells are represented as low then high. Carry and borrow use U<.
: S>D     DUP 0< ;
: D+      >R SWAP >R OVER + DUP ROT U< R> R> + SWAP - ;
: D-      >R SWAP >R 2DUP U< >R - R> R> R> - + ;
: DNEGATE INVERT SWAP INVERT 1+ SWAP OVER 0= - ;
: DABS    DUP 0< IF DNEGATE THEN ;
: D2*     OVER 63 RSHIFT SWAP 1 LSHIFT OR SWAP 1 LSHIFT SWAP ;
: D2/     DUP 63 LSHIFT ROT 1 RSHIFT OR SWAP 2/ ;
: D<      ROT 2DUP = IF 2DROP U< ELSE > NIP NIP THEN ;
: DU<     ROT 2DUP = IF 2DROP U< ELSE SWAP U< NIP NIP THEN ;
: D=      ROT = -ROT = AND ;
: D0<     NIP 0< ;
: D0=     OR 0= ;
: D>S     DROP ;
: DMIN    2OVER 2OVER D< 0= IF 2SWAP THEN 2DROP ;
: DMAX    2OVER 2OVER D< IF 2SWAP THEN 2DROP ;
: M+      S>D D+ ;
