import MaeVerify.Semantics

/-!
# Soundness (ADR-123 D5, T1)

If the kernel accepts a certificate that `φ` has value `b` on snapshot `S`, then `φ` has
value `b` in every completion of `S`.
-/

namespace MaeVerify

variable {S : Snapshot} {M : Model}

/-- A decided term value, as the complete model holds it. -/
def Tv.toOpt : Tv → Option Val
  | .v x => some x
  | _ => none

theorem resolve_sound (hc : Completes S M) {env : Env} :
    ∀ (o : ObjRef) (i : Nat), S.resolve env o = some i → M.resolve env o = some i := by
  intro o i h
  cases o with
  | var v => simpa [Snapshot.resolve, Model.resolve] using h
  | src v =>
    simp only [Snapshot.resolve, Option.bind_eq_some_iff, Option.map_eq_some_iff] at h
    obtain ⟨j, hj, e, ⟨ob, hob, he⟩, rfl⟩ := h
    obtain ⟨m, hm, hk⟩ := hc.keeps j ob hob
    simp [Model.resolve, hj, hm, hk.ends, he]
  | dst v =>
    simp only [Snapshot.resolve, Option.bind_eq_some_iff, Option.map_eq_some_iff] at h
    obtain ⟨j, hj, e, ⟨ob, hob, he⟩, rfl⟩ := h
    obtain ⟨m, hm, hk⟩ := hc.keeps j ob hob
    simp [Model.resolve, hj, hm, hk.ends, he]

/-- An attribute the snapshot decides reads the same in the completion. -/
theorem attr_sound (hc : Completes S M) {env : Env} {o : ObjRef} {k : String} {i : Nat}
    {ob : Obj} (hr : S.resolve env o = some i) (hob : S.objects[i]? = some ob) :
    (ob.cell k = .absent → (M.resolve env o).bind (fun i => M.objects[i]?.bind
      fun m => m.attrs k) = none) ∧
    (∀ x, ob.cell k = .known x → (M.resolve env o).bind (fun i => M.objects[i]?.bind
      fun m => m.attrs k) = some x) := by
  obtain ⟨m, hm, hk⟩ := hc.keeps i ob hob
  have hr' := resolve_sound hc o i hr
  refine ⟨fun h => ?_, fun x h => ?_⟩ <;> simp [hr', hm, hk.absent k, hk.known k, h]

/-- Checked arithmetic decides only what exact arithmetic gives. -/
theorem arith_toOpt {f : Int → Int → Int} {x y : Tv} {ox oy : Option Val}
    (hx : x ≠ .unknown → ox = x.toOpt) (hy : y ≠ .unknown → oy = y.toOpt)
    (h : arith f x y ≠ .unknown) :
    mArith f ox oy = (arith f x y).toOpt := by
  rcases x with _ | _ | (p | b | s) <;> rcases y with _ | _ | (q | c | u) <;>
    simp_all [arith, mArith, Tv.toOpt] <;> split <;> simp_all [Tv.toOpt]

theorem term_sound (hc : Completes S M) {env : Env} :
    ∀ (t : Term), S.term env t ≠ .unknown → M.term env t = (S.term env t).toOpt := by
  intro t
  induction t with
  | int n => simp [Snapshot.term, Model.term, Tv.toOpt]
  | bool b => simp [Snapshot.term, Model.term, Tv.toOpt]
  | sym s => simp [Snapshot.term, Model.term, Tv.toOpt]
  | instant => simp [Snapshot.term, Model.term, Tv.toOpt, hc.instant]
  | attr o k =>
    intro h
    simp only [Snapshot.term] at h ⊢
    cases hr : S.resolve env o with
    | none => simp [hr] at h
    | some i =>
      cases hob : S.objects[i]? with
      | none => simp [hr, hob] at h
      | some ob =>
        have ha := attr_sound (k := k) hc hr hob
        cases hcell : ob.cell k with
        | unknown => simp [hr, hob, hcell] at h
        | absent => simpa [Model.term, Tv.toOpt, hr, hob, hcell] using ha.1 hcell
        | known x => simpa [Model.term, Tv.toOpt, hr, hob, hcell] using ha.2 x hcell
  | add a b iha ihb =>
    intro h
    simp only [Snapshot.term, Model.term] at h ⊢
    exact arith_toOpt iha ihb h
  | sub a b iha ihb =>
    intro h
    simp only [Snapshot.term, Model.term] at h ⊢
    exact arith_toOpt iha ihb h

/-- An atom the snapshot decides has that value in every completion. -/
theorem atom_sound (hc : Completes S M) {env : Env} :
    ∀ (φ : Formula) (b : Bool), S.atom env φ = some b → M.eval env φ = b := by
  intro φ b h
  cases φ with
  | const c => simp_all [Snapshot.atom, Model.eval]
  | eq a c =>
    have ha := term_sound (env := env) hc a
    have hb := term_sound (env := env) hc c
    simp only [Snapshot.atom] at h
    simp only [Model.eval]
    revert ha hb h
    generalize S.term env a = x
    generalize S.term env c = y
    intro ha hb h
    rcases x with _ | _ | xv <;> rcases y with _ | _ | yv <;> simp_all [Tv.toOpt] <;>
      exact (Bool.eq_iff_iff.mpr (by simp)).trans ha
  | lt a c =>
    have ha := term_sound (env := env) hc a
    have hb := term_sound (env := env) hc c
    simp only [Snapshot.atom] at h
    simp only [Model.eval]
    revert ha hb h
    generalize S.term env a = x
    generalize S.term env c = y
    intro ha hb h
    rcases x with _ | _ | (xi | xb | xs) <;> rcases y with _ | _ | (yi | yb | ys) <;>
      simp_all [order, Tv.toOpt]
  | le a c =>
    have ha := term_sound (env := env) hc a
    have hb := term_sound (env := env) hc c
    simp only [Snapshot.atom] at h
    simp only [Model.eval]
    revert ha hb h
    generalize S.term env a = x
    generalize S.term env c = y
    intro ha hb h
    rcases x with _ | _ | (xi | xb | xs) <;> rcases y with _ | _ | (yi | yb | ys) <;>
      simp_all [order, Tv.toOpt]
  | has o k =>
    simp only [Snapshot.atom] at h
    cases hr : S.resolve env o with
    | none => simp [hr] at h
    | some i =>
      cases hob : S.objects[i]? with
      | none => simp [hr, hob] at h
      | some ob =>
        obtain ⟨m, hm, hk⟩ := hc.keeps i ob hob
        have hr' := resolve_sound hc o i hr
        cases hcell : ob.cell k with
        | unknown => simp [hr, hob, hcell] at h
        | absent => simp_all [Model.eval, hk.absent k hcell]
        | known x => simp_all [Model.eval, hk.known k x hcell]
  | same a c =>
    simp only [Snapshot.atom] at h
    cases hra : S.resolve env a with
    | none => simp [hra] at h
    | some i =>
      cases hrc : S.resolve env c with
      | none => simp [hra, hrc] at h
      | some j =>
        simp only [hra, hrc, Option.some.injEq] at h
        rw [← h]
        simp only [Model.eval, resolve_sound hc a i hra, resolve_sound hc c j hrc]
        exact Bool.eq_iff_iff.mpr (by simp)
  | not _ | and _ | or _ | implies _ _ | all _ _ _ | ex _ _ _ | atLeast _ _ _ _ _
  | noPath _ _ _ _ => simp [Snapshot.atom] at h

end MaeVerify
