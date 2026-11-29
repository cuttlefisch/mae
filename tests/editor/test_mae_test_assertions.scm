;; The assertions themselves (scheme/lib/mae-test.scm). A mismatch must raise:
;; if it did not, every Scheme test would pass whatever it checked.
;; Pinned by mutants/scheme-assertions.toml, run by [runner.scheme].
(describe-group "mae-test assertions"
  (lambda ()
    (it-test "should-equal raises on a mismatch"
      (lambda ()
        (should (guard (e (#t #t)) (should-equal 1 2) #f))))
    (it-test "should-equal passes on a match"
      (lambda ()
        (should-equal (list 1 "a") (list 1 "a"))))
    (it-test "should-contain raises when the needle is absent"
      (lambda ()
        (should (guard (e (#t #t)) (should-contain "abc" "z") #f))))))
