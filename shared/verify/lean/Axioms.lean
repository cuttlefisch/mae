import MaeVerify

/-! `scripts/verify-lean.sh axioms` prints these and refuses any axiom beyond Lean's
standard three; a `sorry` anywhere beneath them shows up here as `sorryAx`. -/

open MaeVerify

#print axioms check_sound
#print axioms wfB_wf
#print axioms complete0_completes
#print axioms consistent
#print axioms monotone
