;; External unmetered SBCL baseline for the checked Forth threshold workload.
(declaim (notinline filter-score))

(defun filter-score (count cutoff)
  (declare (optimize (speed 3) (safety 3) (debug 0)))
  (check-type count (integer 0 8223))
  (check-type cutoff (integer 0 4159))
  (let ((total 0))
    (declare (type (integer 0 24669) total))
    (loop for score of-type fixnum downfrom count to 1
          do (incf total (if (> score cutoff) 3 1)))
    total))

(defun batch-checksum ()
  (declare (optimize (speed 3) (safety 3) (debug 0)))
  (let ((checksum 0))
    (declare (type (integer 0 1578816) checksum))
    (dotimes (index 64 checksum)
      (declare (type (integer 0 64) index))
      (incf checksum (filter-score (+ 8192 (logand index 31))
                                  (+ 4096 (logand index 63)))))))

(assert (compiled-function-p #'filter-score))
(dotimes (index 64)
  (let* ((count (+ 8192 (logand index 31)))
         (cutoff (+ 4096 (logand index 63)))
         (expected (+ count (* 2 (- count cutoff)))))
    (assert (= (filter-score count cutoff) expected))))

(format *error-output* "SBCL ~A on ~A, signed ~D-bit fixnums, speed 3, safety 3, ~D timer ticks/second~%"
        (lisp-implementation-version) (machine-type)
        (1+ (integer-length most-positive-fixnum)) internal-time-units-per-second)
(format t "workload,phase,sample,invocations,elapsed_ns,ns_per_invocation,checksum~%")
(dotimes (sample 9)
  (let* ((start (get-internal-real-time))
         (checksum (batch-checksum))
         (ticks (- (get-internal-real-time) start))
         (nanoseconds (/ (* ticks 1000000000) internal-time-units-per-second)))
    (assert (= checksum 1047520))
    (format t "filter,sbcl_unmetered_warm,~D,64,~D,~,2F,~D~%"
            (1+ sample) (round nanoseconds) (/ nanoseconds 64) checksum)))
