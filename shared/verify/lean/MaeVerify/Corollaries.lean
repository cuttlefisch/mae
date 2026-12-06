import MaeVerify.Soundness

/-!
# Consistency and information monotonicity (ADR-123 D5)

Every snapshot has a completion (`complete0`: each unknown read as absent, no object added),
so soundness is not vacuous, and no well-formed snapshot admits certificates for both values
of one formula. A verdict decided on a snapshot holds the same way in every completion of
any snapshot that refines it.
-/

namespace MaeVerify

/-- An object with every unknown attribute read as absent. -/
def Obj.complete0 (o : Obj) : MObj where
  id := o.id
  kind := o.kind
  ends := o.ends
  attrs := fun k => match o.cell k with
    | .known v => some v
    | _ => none

/-- The completion that reads every unknown attribute as absent and adds no object. -/
def Snapshot.complete0 (S : Snapshot) : Model where
  instant := S.instant
  objects := S.objects.map Obj.complete0

theorem complete0_completes (S : Snapshot) : Completes S S.complete0 where
  instant := rfl
  keeps := by
    intro i o h
    exact ⟨o.complete0, by simp [Snapshot.complete0, h],
      { id := rfl, kind := rfl, ends := rfl,
        absent := fun k hk => by simp [Obj.complete0, hk],
        known := fun k x hk => by simp [Obj.complete0, hk] }⟩
  extra := by
    intro i m hi hm
    simp [Snapshot.complete0, List.getElem?_eq_none (by simpa using hi)] at hm

/-- **Consistency.** No well-formed snapshot admits certificates for both values. -/
theorem consistent {S : Snapshot} (hw : S.Wf) {env : Env} {φ : Formula} {c₁ c₂ : Cert}
    (h₁ : check S env φ true c₁ = true) (h₂ : check S env φ false c₂ = true) : False := by
  have := check_sound (complete0_completes S) hw env φ true c₁ h₁
  rw [check_sound (complete0_completes S) hw env φ false c₂ h₂] at this
  cases this

/-- `S'` refines `S`: it fills unknowns or closes kinds, so its completions are among `S`'s. -/
def Refines (S' S : Snapshot) : Prop := ∀ M, Completes S' M → Completes S M

/-- **Information monotonicity.** A verdict decided on `S` holds the same way in every
completion of any snapshot that refines `S`. -/
theorem monotone {S S' : Snapshot} (hr : Refines S' S) (hw : S.Wf) {env : Env} {φ : Formula}
    {b : Bool} {c : Cert} (h : check S env φ b c = true) :
    ∀ M, Completes S' M → M.eval env φ = b :=
  fun M hM => check_sound (hr M hM) hw env φ b c h

end MaeVerify
