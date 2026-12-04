;; The exact numeric tower, through a real editor's Scheme runtime.
;; Each case was a wrong answer before the tower: overflow became a float,
;; division was inexact, comparison went through f64, `exact` truncated.

(describe-group "numeric tower"
  (lambda ()
    (it-test "overflow promotes to an exact bignum"
      (lambda ()
        (should-equal (number->string (* 4611686018427387904 4))
                      "18446744073709551616")
        (should-equal (number->string (+ 9223372036854775807 1))
                      "9223372036854775808")
        (should-equal (* 3037000500 3037000500) 9223372037000250000)))
    (it-test "and comes back down to a fixnum"
      (lambda ()
        (should-equal (- (+ 9223372036854775807 1) 1) 9223372036854775807)))
    (it-test "large literals read exact"
      (lambda ()
        (should (exact? (string->number "18446744073709551616")))
        (should-equal (string->number "18446744073709551616")
                      (expt 2 64))))
    (it-test "division is exact"
      (lambda ()
        (should-equal (number->string (/ 6 4)) "3/2")
        (should-equal (* (/ 1 3) 3) 1)
        (should-equal (+ 1/2 1/3) 5/6)
        (should (inexact? (/ 6.0 4)))))
    (it-test "comparison past 2^53 is exact"
      (lambda ()
        (should (not (= 9007199254740993 9007199254740992)))
        (should (not (= 9007199254740993 9007199254740992.0)))
        (should (< 9007199254740992.0 9007199254740993))))
    (it-test "exact of a float is its exact value"
      (lambda ()
        (should-equal (exact 2.5) 5/2)
        (should-equal #e0.1 1/10)
        (should (not (= (exact 0.1) 1/10)))))
    (it-test "SRFI 151 bitwise subset"
      (lambda ()
        (should-equal (bitwise-xor 12 10) 6)
        (should-equal (bitwise-and -1 255) 255)
        (should-equal (bitwise-not 0) -1)
        (should-equal (arithmetic-shift 1 10) 1024)
        (should-equal (arithmetic-shift -8 -1) -4)
        (should-equal (arithmetic-shift 1 64) 18446744073709551616)
        (should-equal (bit-count 255) 8)
        (should-equal (integer-length 255) 8)))
    (it-test "errors instead of wrong answers"
      (lambda ()
        (should-error (lambda () (/ 1 0)))
        (should-error (lambda () (exact +inf.0)))
        (should-error (lambda () (expt 2 (expt 2 40))))))))
